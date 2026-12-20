use std::sync::Arc;
use std::time::Duration;
use arc_bytes::ArcBytes;
use bevy::platform::collections::HashMap;
use bevy::log::error;
use bevy::prelude::*;
use bevy::tasks::{IoTaskPool, Task};
use bevy::tasks::futures::check_ready;
use bevy::time::common_conditions::on_timer;
use redb::{TableDefinition, TypeName};
use serde::{Deserialize, Serialize};
use crate::saving::WorldStore;
use crate::voxels::{ChunkPos};

pub struct ChunksSavingPlugin;
impl Plugin for ChunksSavingPlugin {
    fn build(&self, app: &mut App) {
        // Flush queue every 10 seconds
        app.add_systems(FixedUpdate, schedule_and_handle_writes.run_if(on_timer(Duration::from_secs_f32(10.0))));
    }
}

pub const CHUNKS_TABLE: TableDefinition<ChunkKey, ChunkSave> = TableDefinition::new("chunks");

#[derive(Serialize, Deserialize, Debug)]
pub enum SaveError {
    Corrupt
}

#[derive(Serialize, Deserialize, Debug, Copy, Clone, Hash, Eq, PartialEq)]
pub struct ChunkKey { pub dim: u32, pub pos: ChunkPos }

impl ChunkKey {
    pub fn new(pos: ChunkPos) -> Self {
        ChunkKey { dim: 0, pos }
    }

    pub fn with_dim(mut self, dim: u32) -> Self {
        self.dim = dim;
        self
    }
}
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
    #[serde(default, deserialize_with = "de_owned")]
    pub entities: Option<ArcBytes<'static>>,
}

fn de_owned<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<ArcBytes<'static>>, D::Error> where D: serde::Deserializer<'de> {
    Ok(Option::<ArcBytes<'de>>::deserialize(d)?.map(ArcBytes::into_owned))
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
        self.entities = entities.map(ArcBytes::from);
        self
    }

    pub fn get_entities(&self) -> Option<ArcBytes<'static>> {
         self.entities.clone()
    }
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

#[derive(Resource, Default, Debug)]
pub struct ChunkSaveQueue {
    waiting: HashMap<ChunkKey, ChunkSave>,
    writing: Arc<HashMap<ChunkKey, ChunkSave>>,
    write_task: Option<Task<bevy::prelude::Result<(), redb::Error>>>,
}

impl ChunkSaveQueue {
    pub fn new() -> Self {
        ChunkSaveQueue {
            waiting: HashMap::new(),
            writing: Arc::new(HashMap::new()),
            write_task: None,
        }
    }
    pub fn get(&self, key: &ChunkKey) -> Option<&ChunkSave> {
        self.waiting.get(key).or_else(|| self.writing.get(key))
    }

    pub fn add_save(&mut self, key: ChunkKey, save: ChunkSave) {
        self.waiting.insert(key, save);
    }

    pub fn begin_write_to_store(&mut self, store: WorldStore) {
        if self.write_task.is_some() { return; }

        let Some(writing) = Arc::get_mut(&mut self.writing) else {
            warn!("Attempted to modify the writing queue while a write task was running");
            return;
        };

        let waiting = std::mem::take(&mut self.waiting);
        writing.extend(waiting);

        let writing_handle = self.writing.clone();

        self.write_task = Some(IoTaskPool::get().spawn(async move {
            store.extend(writing_handle)
        }));
    }
}

fn schedule_and_handle_writes(
    mut chunk_save_queue: ResMut<ChunkSaveQueue>,
    store: Res<WorldStore>,
) {
    if let Some(task) = &mut chunk_save_queue.write_task {
        let Some(result) = check_ready(task) else { return };

        if let Err(err) = result {
            error!("Failed to save chunks from queue: {err}");
        } else {
            chunk_save_queue.writing = Arc::new(HashMap::new())
        }

        chunk_save_queue.write_task = None;
    }

    chunk_save_queue.begin_write_to_store(store.clone());
}