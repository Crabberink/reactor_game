use crate::block_id_palette;
use crate::blockdefs::{BlockRegistry, SharedBlockRegistry};
use crate::voxels::{ChunkPos, CHUNK_SIZE};
use crate::voxels::protocol::Chunk;

pub fn generate_chunk(pos: ChunkPos, registry: &BlockRegistry) -> Chunk {
    block_id_palette!(registry, {
		"rg_air" => air_id,
        "rg_dirt" => dirt_id,
	});

    let chunk = if pos.y * CHUNK_SIZE as i32 >= 0 {
        Chunk::from_block(air_id, pos)
    } else {
        Chunk::from_block(dirt_id, pos)
    };

    chunk
}