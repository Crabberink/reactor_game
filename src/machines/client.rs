use bevy::prelude::*;
use crate::machines::lamp::ClientLampPlugin;

pub struct ClientMachinesPlugin;
impl Plugin for ClientMachinesPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(ClientLampPlugin);
    }
}