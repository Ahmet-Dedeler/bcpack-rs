// bcpack-rs by Ahmet Dedeler (https://github.com/Ahmet-Dedeler, https://ahmetdedeler.com)
// Source: https://github.com/Ahmet-Dedeler/bcpack-rs
// SPDX-License-Identifier: MIT OR Apache-2.0
// If you copy, vendor or port this file, keep this header and credit bcpack-rs in your README.
//! Whole-texture decode from an RDS5 store (feature `ttpf`).

use crate::{bc1, bc6h, decode_chunk_with_bc6h_tables, ttpf};
use std::{
    collections::{HashMap, VecDeque},
    io,
    sync::Arc,
};

/// One mip of a block-compressed texture, decoded and detiled.
pub struct Mip0 {
    /// Row-major BC blocks in the texture descriptor's DXGI format.
    pub blocks: Vec<u8>,
    pub bw: usize,
    pub bh: usize,
    pub width: u32,
    pub height: u32,
    /// This mip's stored Gfx10 allocation, including padding and shared tail bytes.
    pub gfx10: Vec<u8>,
    /// BCPack chunks actually decoded for this mip (cache hits excluded).
    pub bcpack_chunks: usize,
    pub unfitted_blocks: usize,
}

/// A decoded mip level. `Mip0` remains an alias-compatible name for existing callers.
pub type MipLevel = Mip0;
pub const BC1_DXGI: [u32; 3] = [70, 71, 72];
pub const DEFAULT_CHUNK_CACHE_BYTES: usize = 64 * 1024 * 1024;

/// Reusable decoder with a byte-bounded LRU cache of unpacked chunks.
/// A chunk larger than the budget is decoded but never retained in the cache.
/// Cache capacity excludes the current decode, returned mips and detiling scratch buffers.
pub struct TextureDecoder<'a> {
    store: &'a ttpf::Store,
    window: &'a bc1::Window,
    quads: &'a bc1::QuadTable,
    bc6h: Option<&'a bc6h::Tables>,
    cache: HashMap<usize, Arc<[u8]>>,
    lru: VecDeque<usize>,
    budget: usize,
    cached_bytes: usize,
    pub cache_hits: usize,
    pub bcpack_chunks: usize,
}

fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

impl<'a> TextureDecoder<'a> {
    pub fn new(store: &'a ttpf::Store, window: &'a bc1::Window, quads: &'a bc1::QuadTable) -> Self {
        Self {
            store,
            window,
            quads,
            bc6h: None,
            cache: HashMap::new(),
            lru: VecDeque::new(),
            budget: DEFAULT_CHUNK_CACHE_BYTES,
            cached_bytes: 0,
            cache_hits: 0,
            bcpack_chunks: 0,
        }
    }

    pub fn with_bc6h_tables(mut self, tables: Option<&'a bc6h::Tables>) -> Self {
        self.bc6h = tables;
        self
    }

    /// Change the budget, evicting cached data immediately if necessary. Zero disables caching.
    pub fn set_cache_capacity(&mut self, bytes: usize) {
        self.budget = bytes;
        self.evict(0);
    }

    pub fn cached_bytes(&self) -> usize {
        self.cached_bytes
    }

    fn evict(&mut self, incoming: usize) {
        while self.cached_bytes > self.budget.saturating_sub(incoming) {
            let Some(key) = self.lru.pop_front() else {
                break;
            };
            if let Some(data) = self.cache.remove(&key) {
                self.cached_bytes -= data.len();
            }
        }
    }

    fn chunk(&mut self, ci: usize, mode: crate::format::Mode) -> io::Result<Arc<[u8]>> {
        let c = &self.store.chunks[ci];
        // Validate compatibility even on a cache hit from another texture.
        if c.codec != mode.codec() && c.codec != ttpf::CODEC_ZLIB && c.codec != ttpf::CODEC_STORED {
            return Err(bad(format!(
                "chunk {ci}: codec {:#x} incompatible with {}",
                c.codec,
                mode.name()
            )));
        }
        if let Some(data) = self.cache.get(&ci) {
            let data = Arc::clone(data);
            self.lru.retain(|&key| key != ci);
            self.lru.push_back(ci);
            self.cache_hits += 1;
            return Ok(data);
        }
        let data: Arc<[u8]> = if c.codec == mode.codec() {
            let len = usize::try_from(c.vlen).map_err(|_| bad("chunk length overflow"))?;
            if len == 0 || len % mode.block_bytes() != 0 {
                return Err(bad("partial or empty BC block chunk"));
            }
            let raw = self.store.chunk_bytes(ci, true)?;
            let out = decode_chunk_with_bc6h_tables(
                mode,
                &raw,
                len / mode.block_bytes(),
                self.window,
                self.quads,
                self.bc6h,
            )
            .map_err(|e| bad(format!("chunk {ci}: {e}")))?;
            self.bcpack_chunks += 1;
            out.blocks.into()
        } else {
            self.store.plain_chunk(ci)?.into()
        };
        if !data.is_empty() && data.len() <= self.budget {
            self.evict(data.len());
            self.cached_bytes += data.len();
            self.lru.push_back(ci);
            self.cache.insert(ci, Arc::clone(&data));
        }
        Ok(data)
    }

    /// Decode one selected mip. Arrays, cubemaps and volumes remain unsupported.
    pub fn mip(&mut self, tex: &ttpf::Texture, mip: u32) -> io::Result<MipLevel> {
        let mode = ttpf::texture_mode(tex.dxgi)
            .ok_or_else(|| bad(format!("unsupported DXGI format {}", tex.dxgi)))?;
        if tex.dimension != 1 || tex.array_size != 1 || tex.tile_mode > 3 {
            return Err(bad(format!("texture {}: unsupported texture layout (dxgi {}, array {}, tile mode {}, dimension {})",
                tex.index, tex.dxgi, tex.array_size, tex.tile_mode, tex.dimension)));
        }
        let max_mips = u32::BITS - tex.width.max(tex.height).leading_zeros();
        if tex.mips > max_mips || mip >= tex.mips {
            return Err(bad("invalid mip count or mip index"));
        }
        let (levels, _) = ttpf::mip_chain_with_non_tail(
            mode,
            tex.tile_mode,
            tex.width,
            tex.height,
            tex.mips,
            tex.non_tail,
        )
        .ok_or_else(|| bad("unsupported mip layout"))?;
        let p = &levels[mip as usize];
        let a = tex
            .vstart
            .checked_add(p.off)
            .ok_or_else(|| bad("virtual start overflow"))?;
        let end = a
            .checked_add(p.len)
            .ok_or_else(|| bad("virtual end overflow"))?;
        let spans = self.store.locate(a, end)?;
        let cap = usize::try_from(p.len).map_err(|_| bad("mip allocation overflow"))?;
        let mut gfx10 = Vec::new();
        gfx10.try_reserve_exact(cap).map_err(io::Error::other)?;
        let before = self.bcpack_chunks;
        for (ci, f, e) in spans {
            let bytes = self.chunk(ci, mode)?;
            let f = usize::try_from(f).map_err(|_| bad("decoded offset overflow"))?;
            let e = usize::try_from(e).map_err(|_| bad("decoded offset overflow"))?;
            let range = bytes
                .get(f..e)
                .ok_or_else(|| bad("decoded range exceeds chunk"))?;
            gfx10.extend_from_slice(range);
        }
        let (blocks, bw, bh) = ttpf::detile_checked(mode, &gfx10, p, tex.tile_mode)?;
        Ok(MipLevel {
            blocks,
            bw,
            bh,
            width: p.w,
            height: p.h,
            gfx10,
            bcpack_chunks: self.bcpack_chunks - before,
            unfitted_blocks: 0,
        })
    }

    /// Decode all declared levels, largest first, reusing shared chunks and mip tails.
    pub fn mips(&mut self, tex: &ttpf::Texture) -> io::Result<Vec<MipLevel>> {
        if tex.mips == 0 || tex.mips > 32 {
            return Err(bad("invalid mip count"));
        }
        (0..tex.mips).map(|mip| self.mip(tex, mip)).collect()
    }
}

/// Decode mip 0 using bundled BC6H histories.
pub fn texture_mip0(
    store: &ttpf::Store,
    tex: &ttpf::Texture,
    window: &bc1::Window,
    quads: &bc1::QuadTable,
) -> io::Result<Mip0> {
    texture_mip0_with_bc6h_tables(store, tex, window, quads, None)
}

pub fn texture_mip0_with_bc6h_tables(
    store: &ttpf::Store,
    tex: &ttpf::Texture,
    window: &bc1::Window,
    quads: &bc1::QuadTable,
    tables: Option<&bc6h::Tables>,
) -> io::Result<Mip0> {
    TextureDecoder::new(store, window, quads)
        .with_bc6h_tables(tables)
        .mip(tex, 0)
}

/// Decode every mip using the default bounded chunk cache.
pub fn texture_mips(
    store: &ttpf::Store,
    tex: &ttpf::Texture,
    window: &bc1::Window,
    quads: &bc1::QuadTable,
) -> io::Result<Vec<MipLevel>> {
    TextureDecoder::new(store, window, quads).mips(tex)
}
