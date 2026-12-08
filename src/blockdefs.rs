use std::sync::Arc;
use bevy::asset::io::Reader;
use bevy::asset::{Asset, AssetLoader, LoadContext, LoadedFolder};
use bevy::ecs::system::SystemParam;
use bevy::pbr::ExtendedMaterial;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::reflect::serde::{TypedReflectDeserializer};
use clap::builder::Str;
use serde::de::DeserializeSeed;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use log::info;
use crate::LoadingState;
use crate::voxels::mesh::{ChunkMaterialRes, VoxelMaterial, VoxelMaterialExtension};

pub struct BlocksPlugin;
impl Plugin for BlocksPlugin {
	fn build(&self, app: &mut App) {		
		app
			.init_resource::<BlockAssets>()
			.init_resource::<BlockRegistry>()
			.init_asset::<BlockDefinition>()
			.init_asset_loader::<BlockDefinitionAssetLoader>()
			.add_systems(Startup, load_blocks)
			.add_systems(Update, register_blocks.run_if(in_state(LoadingState::Loading)))
			.add_systems(Update, setup_block_entities.run_if(in_state(LoadingState::PreparingEntities)));
	}
}

#[allow(dead_code)]
#[derive(Asset, TypePath, Deserialize, Clone, Debug)]
pub struct BlockDefinition {
	// Defined values
	pub name: String,
	pub key: String,
	#[serde(default)]
	pub hardness: f32,
	#[serde(default = "default_false")]
	pub transparent: bool,
	#[serde(default = "default_false")]
	pub empty: bool,
	#[serde(default = "default_true")]
	pub solid: bool,
	#[serde(default = "default_texture")]
	pub texture: String,
	#[serde(default)]
	pub entity_comps: HashMap<String, ron::Value>,

	// Generated values
	#[serde(skip)]
	pub uv_rect: Rect,
}

fn default_texture() -> String { 
	"textures/TestTexture.png".to_string()
}

fn default_true() -> bool {
	true
}

fn default_false() -> bool {
	false
}

pub type BlockId = u16;

#[derive(Resource, Default, Clone)]
pub struct BlockRegistry {
	definitions: Vec<BlockDefinition>,
	key_to_id: HashMap<String, BlockId>,
	id_to_key: HashMap<BlockId, String>,
}

#[allow(dead_code)]
impl BlockRegistry {
	pub fn get_id(&self, key: &str) -> Option<BlockId> {
		self.key_to_id.get(key).copied()
	}
	pub fn get_key(&self, id: BlockId) -> Option<&String> {
		self.id_to_key.get(&id)
	}

	pub fn get_def(&self, id: BlockId) -> Option<&BlockDefinition> {
		if id >= self.definitions.len() as u16 {
			return None;
		}

		Some(&self.definitions[id as usize])
	}

	fn register(&mut self, block_def: BlockDefinition) {
		let id: BlockId = self.definitions.len() as BlockId;
		self.key_to_id.insert(block_def.key.clone(), id);
		self.id_to_key.insert(id, block_def.key.clone());
		self.definitions.push(block_def);
	}
}

#[derive(Resource, Default, Deref, DerefMut, Clone)]
pub struct SharedBlockRegistry(Arc<BlockRegistry>);

#[derive(Default, TypePath)]
struct BlockDefinitionAssetLoader;

#[non_exhaustive]
#[derive(Debug, Error)]
enum BlockDefinitionLoadError {
	#[error("Could not load asset: {0}")]
	Io(#[from] std::io::Error),

	#[error("Could not parse RON: {0}")]
	RonSpannedError(#[from] ron::error::SpannedError),
}

impl AssetLoader for BlockDefinitionAssetLoader {
	type Asset = BlockDefinition;
	type Settings = ();
	type Error = BlockDefinitionLoadError;
	async fn load(
		&self,
		reader: &mut dyn Reader,
		_settings: &(), // tf is this shit man I'm boutta quit
		_load_context: &mut LoadContext<'_>,
	) -> Result<Self::Asset, Self::Error> {
		let mut bytes = Vec::new();
		reader.read_to_end(&mut bytes).await?;

		let block_def = ron::de::from_bytes::<BlockDefinition>(&bytes)?;

		Ok(block_def)
	}

	fn extensions(&self) -> &[&str] {
		&["block.ron"]
	}
}

#[derive(Resource, Default)]
struct BlockAssets {
	defs_folder: Handle<LoadedFolder>,
	textures_folder: Handle<LoadedFolder>,
}

fn load_blocks(mut state: ResMut<BlockAssets>, asset_server: Res<AssetServer>) {
	state.defs_folder = asset_server.load_folder("blocks");
	state.textures_folder = asset_server.load_folder("textures");
}

fn build_block_atlas(
	folder: &LoadedFolder,
	images: &mut ResMut<Assets<Image>>,
) -> (TextureAtlasLayout, TextureAtlasSources, Handle<Image>) {
	let mut builder = TextureAtlasBuilder::default();
	builder.padding(uvec2(2, 2));
	
	for handle in folder.handles.iter() {
		let id = handle.id().typed_unchecked::<Image>();
		let Some(texture) = images.get(id) else {
			warn!("Theres a weird ass NOT TEXTURE in the TEXTURES folder ya genius: {:?}", handle.path());
			continue;
		};
		builder.add_texture(Some(id), texture);
	}

	let (layout, sources, atlas_texture) = builder.build().unwrap();
	let texture = images.add(atlas_texture);

	(layout, sources, texture)
}

#[derive(SystemParam)]
struct BlockRegisterParams<'w> {
	block_assets: Res<'w, BlockAssets>,
	loaded_folders: Res<'w, Assets<LoadedFolder>>,
	block_definitions: Res<'w, Assets<BlockDefinition>>,
	asset_server: Res<'w, AssetServer>,
	images: Option<ResMut<'w, Assets<Image>>>,
	materials: Option<ResMut<'w, Assets<VoxelMaterial>>>,
}

fn register_blocks(
	params: BlockRegisterParams,
	mut commands: Commands,
	mut next_state: ResMut<NextState<LoadingState>>,
	mut registry: ResMut<BlockRegistry>,
) {
	let Some(blocks_folder) = params.loaded_folders.get(&params.block_assets.defs_folder) else {
		info_once!("register_blocks: waiting for the DEFS folder");
		return;
	};

	let Some(mut images) = params.images else {
		next_state.set(LoadingState::PreparingEntities);
		info!("Skipping loading block atlas and materials");

		for handle in &blocks_folder.handles {
			let typed_handle = handle.id().typed::<BlockDefinition>();
			let Some(def) = params.block_definitions.get(typed_handle) else {
				continue;
			};
			
			registry.register(def.clone());
		}


		commands.insert_resource(SharedBlockRegistry(Arc::new(registry.clone())));

		info!("SharedBlockRegistry has been setup!");

		return;
	};

	let Some(texture_folder) = params.loaded_folders.get(&params.block_assets.textures_folder) else {
		info_once!("register_blocks: waiting for the TEX folder");
		return;
	};

	info!("loading block atlas");

	next_state.set(LoadingState::PreparingEntities);
	
	let (layout, sources, atlas) = build_block_atlas(texture_folder, &mut images);

	for handle in &blocks_folder.handles {
		let typed_handle = handle.id().typed::<BlockDefinition>();
		let Some(def) = params.block_definitions.get(typed_handle) else {
			continue;
		};

		let Some(texture): Option<Handle<Image>> = params.asset_server.get_handle(def.texture.clone()) else {
			warn!("Texture not available: {}! Are you sure its in the \\textures folder? The blockdef {} has been skipped", def.texture, def.key);
			continue;
		};

		let Some(uv_rect) = sources.uv_rect(&layout, &texture) else {
			warn!("Texture not part of atlas: {}! The blockdef {} has been skipped.", def.texture, def.key);
			continue;
		};

		let mut registered_def = def.clone();
		registered_def.uv_rect = uv_rect;

		registry.register(registered_def);
	}

	info!("Blockdefs have been registered!");

	commands.insert_resource(SharedBlockRegistry(Arc::new(registry.clone())));

	info!("SharedBlockRegistry has been setup!");

	let Some(mut materials) = params.materials else { return; };
	let material_handle = materials.add(
		ExtendedMaterial {
			base: StandardMaterial::default(),
			extension: VoxelMaterialExtension { atlas },
		}
	);

	commands.insert_resource(ChunkMaterialRes(material_handle));

	info!("Material resource created!");
}

#[derive(Resource, Default, Debug)]
pub struct BlockPrefabRegistry(pub HashMap<BlockId, Vec<Box<dyn PartialReflect>>>);

fn setup_block_entities(world: &mut World) {
	let block_registry = world.resource::<BlockRegistry>();
	let app_types = world.resource::<AppTypeRegistry>().clone();
	let types = app_types.read();

	info!("Setting up block prefabs");
	let mut prefabs: HashMap<BlockId, Vec<Box<dyn PartialReflect>>> = HashMap::new();

	for def in &block_registry.definitions {
		if def.entity_comps.is_empty() { continue; }
		let mut comps: Vec<Box<dyn PartialReflect>> = Vec::new();

		for (comp_path, comp_values) in &def.entity_comps {
			let Some(reg) = types.get_with_type_path(comp_path).or_else(|| types.get_with_short_type_path(comp_path)) else {
				error!("block '{}': unknown component: '{comp_path}'", def.key);
				continue;
			};

			let comp_deserializer = TypedReflectDeserializer::new(reg, &types);
			let comp = match comp_deserializer.deserialize(comp_values.clone()) {
				Ok(comp) => comp,
				Err(e) => {
					error!("block '{}': bad data for component '{comp_path}': {e}", def.key);
					continue;
				}
			};

			comps.push(comp);
		}

		if comps.is_empty() { continue; }

		let id = block_registry.key_to_id.get(&def.key).unwrap();

		prefabs.insert(*id, comps);
	}

	world.insert_resource(BlockPrefabRegistry(prefabs));

	world.resource_mut::<NextState<LoadingState>>().set(LoadingState::Loaded);
}

#[macro_export]
macro_rules! block_id_palette {
	( $registry:expr, { $($key:literal => $name:ident),* $(,)?}) => {
		$(

			let $name = $registry.get_id($key).unwrap_or_else(|| {
				bevy::log::error!("Failed to get a block id for key: '{}'!", $key);
				return 0;
			});
		)*
	};
}