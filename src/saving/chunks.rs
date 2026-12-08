use std::borrow::Cow;
use std::cmp::Ordering;
use bevy::math::IVec3;
use redb::{TableDefinition, TypeName};
use serde::{Deserialize, Serialize};
use crate::voxels::{ChunkPos};
use crate::voxels::protocol::Chunk;

pub const CHUNKS_TABLE: TableDefinition<ChunkKey, ChunkSave> = TableDefinition::new("chunks");

#[derive(Serialize, Deserialize, Debug)]
pub enum SaveError {
    Corrupt
}

#[derive(Serialize, Deserialize, Debug)]
pub struct ChunkKey { pub dim: u32, pub pos: ChunkPos }
fn enc(v: i32) -> [u8; 4] { ((v as u32) ^ 0x8000_0000).to_be_bytes() }
fn dec(b: &[u8]) -> i32 { (u32::from_be_bytes(b.try_into().unwrap()) ^ 0x8000_0000) as i32 }
impl redb::Value for ChunkKey {
    type SelfType<'a> = ChunkKey where Self: 'a;
    type AsBytes<'a> = [u8; 16] where Self: 'a;

    fn fixed_width() -> Option<usize> { Some(16) }

    fn from_bytes<'a>(d: &'a [u8]) -> ChunkKey where Self: 'a {
        ChunkKey {
            dim: u32::from_be_bytes(d[0..4].try_into().unwrap()),
            pos: IVec3::new(dec(&d[4..8]), dec(&d[8..12]), dec(&d[12..16])),
        }
    }

    fn as_bytes<'a, 'b: 'a>(k: &'a ChunkKey) -> [u8; 16] where Self: 'b {
        let mut out = [0u8; 16];
        out[0..4].copy_from_slice(&k.dim.to_be_bytes());
        out[4..8].copy_from_slice(&enc(k.pos.x));
        out[8..12].copy_from_slice(&enc(k.pos.y));
        out[12..16].copy_from_slice(&enc(k.pos.z));
        out
    }

    fn type_name() -> redb::TypeName { redb::TypeName::new("reactor_game::saving::ChunkKey") }
}

impl redb::Key for ChunkKey {
    fn compare(a: &[u8], b: &[u8]) -> std::cmp::Ordering { a.cmp(b) }
}

#[derive(Serialize, Deserialize, Debug)]
pub struct ChunkSave {
    pub version: u32,
    pub palette: Vec<String>,
    pub log2_bits: u8,
    #[serde(with = "serde_bytes")]
    pub words: Vec<u8>,
    pub entities: Option<Vec<u8>>,
}

impl ChunkSave {
    fn invalid() -> Self {
        ChunkSave {
            version: 0xFFFF_FFFF,
            palette: vec![],
            log2_bits: 0xFF,
            words: vec![],
            entities: None,
        }
    }

    pub fn with_entities(mut self, entities: Option<Vec<u8>>) -> Self {
        self.entities = entities;
        self
    }
    
    pub fn take_entities(&mut self) -> Option<Vec<u8>> { self.entities.take() }
}

impl redb::Value for ChunkSave {
    type SelfType<'a> = Self where Self: 'a;
    type AsBytes<'a> = Vec<u8> where Self: 'a;
    const NICHE: Option<&'static [u8]> = None;
    fn fixed_width() -> Option<usize> { None }
    fn from_bytes<'a>(data: &'a [u8]) -> Self::SelfType<'a> where Self: 'a
    {
        let Ok(raw) = lz4_flex::decompress_size_prepended(data) else { return Self::invalid(); };

        let Ok(save) = rmp_serde::from_slice(&raw) else { return Self::invalid(); };

        save
    }

    fn as_bytes<'a, 'b: 'a>(value: &'a Self::SelfType<'b>) -> Self::AsBytes<'a> where Self: 'b
    {
        let raw = rmp_serde::to_vec(value).expect("Failed to serialize chunk save");

        lz4_flex::compress_prepend_size(&raw)
    }

    fn type_name() -> TypeName { TypeName::new("reactor_game::saving::ChunkSave") }
}