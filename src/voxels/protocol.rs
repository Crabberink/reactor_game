use std::sync::Arc;
use crate::blockdefs::{BlockId, BlockRegistry};
use crate::voxels::*;
use bevy::prelude::*;
use lightyear::prelude::*;
use serde::{Deserialize, Serialize};
use crate::saving::chunks::{ChunkSave, SaveError};
use crate::saving::SAVE_VERSION;
use crate::voxels::entities::BlockEntity;

pub struct VoxelsProtocolPlugin;

impl Plugin for VoxelsProtocolPlugin {
    fn build(&self, app: &mut App) {
        app.component::<Chunk>().replicate_diff();
        app.component::<BlockEntity>().replicate();
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Reflect)]
pub struct PalettedData {
    types: Vec<BlockId>,
    log2_bits: u8,
    data: Vec<u64>
}

impl PalettedData {
    fn log2_width_for(palette_len: usize) -> u8 {
        let needed = (usize::BITS - (palette_len - 1).leading_zeros()).max(1);
        needed.next_power_of_two().trailing_zeros() as u8 // 1,2,4,8,16 -> 0..4
    }

    fn set_raw(&mut self, i: usize, raw: u64) {
        let bit = i << self.log2_bits;
        let width = 1usize << self.log2_bits;
        let mask = ((1u64 << width) - 1) << (bit & 63);
        let word = &mut self.data[bit >> 6];
        *word = (*word & !mask) | (raw << (bit & 63));
    }

    pub fn set(&mut self, i: usize, id: BlockId) {
        let raw = match self.types.iter().position(|&t| t == id) {
            Some(p) => p,
            None => {
                self.types.push(id);
                let new_log2 = Self::log2_width_for(self.types.len());
                if new_log2 != self.log2_bits {
                    self.repack(new_log2);
                }
                self.types.len() - 1
            }
        };
        self.set_raw(i, raw as u64);
    }


    fn raw_get(data: &[u64], log2: u8, i: usize) -> u64 {
        let bit = i << log2;
        let width = 1usize << log2;
        (data[bit >> 6] >> (bit & 63)) & ((1u64 << width) - 1)
    }

    fn raw_set(data: &mut [u64], log2: u8, i: usize, v: u64) {
        let bit = i << log2;
        let width = 1usize << log2;
        let shift = bit & 63;
        let mask = ((1u64 << width) - 1) << shift;
        let word = &mut data[bit >> 6];
        *word = (*word & !mask) | (v << shift);
    }
    fn words_for(log2: u8) -> usize {
        (CHUNK_SIZE*CHUNK_SIZE*CHUNK_SIZE << log2).div_ceil(64)
    }
    fn repack(&mut self, new_log2: u8) {
        let mut new_data = vec![0u64; Self::words_for(new_log2)];
        for i in 0..(CHUNK_SIZE*CHUNK_SIZE*CHUNK_SIZE) {
            Self::raw_set(&mut new_data, new_log2, i, Self::raw_get(&self.data, self.log2_bits, i));
        }
        self.data = new_data;
        self.log2_bits = new_log2;
    }

    pub fn new(first: BlockId) -> Self {
        Self { types: vec![first], log2_bits: 0, data: vec![0; Self::words_for(0)] }
    }

    pub fn get(&self, i: usize) -> BlockId {
        self.types[Self::raw_get(&self.data, self.log2_bits, i) as usize]
    }
}

impl PalettedData {
    /// Builds a new PalettedData that doesn't contain unused entries
    fn compacted(&self) -> Self {
        let mut out = Self::new(self.get(0));
        for i in 1..CHUNK_VOLUME { out.set(i, self.get(i)); } // set() builds a minimal palette
        out
    }

    pub fn to_save_representation(&self, name_of: impl Fn(BlockId) -> String) -> ChunkSave {
        let t = self.compacted();

        let data = t.data.iter().flat_map(|w| w.to_le_bytes()).collect();
        let names: Vec<String> = t.types.iter().map(|&id| name_of(id)).collect();

        ChunkSave {
            version: SAVE_VERSION,
            palette: names,
            words: data,
            log2_bits: t.log2_bits,
            entities: None,
        }
    }

    pub fn from_save_representation(
        types: Vec<BlockId>,
        log2_bits: u8,
        bytes: &[u8]
    ) -> Result<Self, SaveError> {
        if log2_bits > size_of::<BlockId>() as u8 || types.is_empty() { return Err(SaveError::Corrupt); }
        if bytes.len() != Self::words_for(log2_bits) * 8 { return Err(SaveError::Corrupt); }

        let data: Vec<u64> = bytes.chunks_exact(8)
            .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
            .collect();

        let this = Self { types, data, log2_bits };

        if (0..CHUNK_VOLUME).any(|i| Self::raw_get(&this.data, log2_bits, i) as usize >= this.types.len()) {
            return Err(SaveError::Corrupt);
        }

        Ok(this)
    }
}

#[derive(Component, Serialize, Deserialize, Reflect, Clone)]
pub struct Chunk {
    pub coord: ChunkPos,
    data: Arc<PalettedData>,
}

const N: usize = CHUNK_SIZE;
impl Chunk {
    fn idx(x: usize, y: usize, z: usize) -> usize {
        debug_assert!(x < N && y < N && z < N);
        (y * N + z) * N + x // y-major: each horizontal layer is contiguous
    }

    pub fn get_voxel(&self, local_pos: LocalChunkPos) -> BlockId {
        self.data.get(Self::idx(local_pos.x as usize, local_pos.y as usize, local_pos.z as usize))
    }

    pub fn set_voxel(&mut self, local_pos: LocalChunkPos, block_id: BlockId) {
        Arc::make_mut(&mut self.data).set(Self::idx(local_pos.x as usize, local_pos.y as usize, local_pos.z as usize), block_id)
    }

    pub fn get_voxel_xyz(&self, x: usize,  y: usize, z: usize) -> BlockId {
        self.data.get(Self::idx(x,y,z))
    }

    pub fn set_voxel_xyz(&mut self, x: usize,  y: usize, z: usize, block_id: BlockId) {
        Arc::make_mut(&mut self.data).set(Self::idx(x,y,z), block_id)
    }

    pub fn from_block(block: BlockId, pos: ChunkPos) -> Self {
        Chunk {
            coord: pos,
            data: Arc::new(PalettedData::new(block)),
        }
    }

    pub fn from_save(save: &ChunkSave, pos: ChunkPos, block_registry: &BlockRegistry) -> Result<Self, SaveError> {
        let types: Vec<BlockId> = save.palette.iter().map(|name| {
            block_registry.get_id(name).unwrap_or_else(|| {
                error!("Failed to get a block id for key: '{}'!", name);
                return 0;
            })
        }).collect();

        let data = PalettedData::from_save_representation(
            types,
            save.log2_bits,
            save.words.as_slice(),
        )?;

        Ok(Chunk {
            coord: pos,
            data: Arc::new(data),
        })
    }

    pub fn to_save(&self, block_registry: &BlockRegistry) -> ChunkSave {
        self.data.to_save_representation(|id| {
            let Some(key) = block_registry.get_key(id) else {
                return "rg_err".to_string();
            };

            key.clone()
        })
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ChunkDif {
    pub(crate) id: BlockId,
    pub(crate) pos: ChunkPos,
}

impl bevy_replicon::prelude::Diffable for Chunk {
    type Diff = ChunkDif;

    fn apply_diff(&mut self, diff: &Self::Diff) -> Result<()> {
        self.set_voxel(diff.pos, diff.id);
        Ok(())
    }
}