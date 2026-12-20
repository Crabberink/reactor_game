use std::path::{Path, PathBuf};
use std::sync::Arc;
use bevy::prelude::*;
use bevy::platform::collections::HashMap;
use redb::{Database, ReadableDatabase, ReadableTable};
use crate::saving::chunks::{ChunkKey, ChunkSave, ChunkSaveQueue, CHUNKS_TABLE, ChunksSavingPlugin};

pub mod chunks;

pub struct SavingPlugin;
impl Plugin for SavingPlugin {
    fn build(&self, app: &mut App) {
        let saves_root = PathBuf::from("saves");

        std::fs::create_dir_all(&saves_root).unwrap_or_else(|e| panic!("Failed to create {saves_root:?}: {:?}", e));

        let path = saves_root.join("save.rg.redb");
        let store = WorldStore::open(&path).unwrap_or_else(|e| {
            panic!("cannot open world file {path:?} (is another instance using it?): {e}")
        });

        app.add_plugins(ChunksSavingPlugin);

        app.insert_resource(store);
        app.insert_resource(ChunkSaveQueue::default());
    }
}

pub const SAVE_VERSION: u32 = 01_00_000;

#[derive(Resource, Clone, Debug, Deref, DerefMut)]
pub struct WorldStore(Arc<Database>);

impl WorldStore {
    pub fn open(path: &Path) -> Result<Self, redb::Error> {
        let db = Database::create(path)?;
        let txn = db.begin_write()?;

        txn.open_table(CHUNKS_TABLE)?;
        txn.commit()?;

        Ok(Self(Arc::new(db)))
    }

    pub fn extend(&self, map: Arc<HashMap<ChunkKey, ChunkSave>>) -> Result<(), redb::Error> {
        let txn = self.0.begin_write()?;
        {
            let mut table = txn.open_table(CHUNKS_TABLE)?;

            for (key, save) in map.iter() {
                table.insert(key, save)?;
            }
        }

        txn.commit()?;
        Ok(())
    }

    pub fn get(&self, key: ChunkKey) -> Result<Option<ChunkSave>, redb::Error> {
        let txn = self.0.begin_read()?;
        let table = txn.open_table(CHUNKS_TABLE)?;

        Ok(table.get(key)?.map(|guard| guard.value()))
    }
}