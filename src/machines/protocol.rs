use bevy::prelude::*;
use crate::machines::lamp::LampProtocolPlugin;

pub struct MachinesProtocolPlugin;
impl Plugin for MachinesProtocolPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(LampProtocolPlugin);
    }
}