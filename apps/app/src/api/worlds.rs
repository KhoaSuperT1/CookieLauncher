use crate::api::Result;
use either::Either;
use enumset::EnumSet;
use tauri::{AppHandle, Manager, Runtime};
use theseus::instance::{self, QuickPlayType, get_full_path};
use theseus::prelude::ProcessMetadata;
use theseus::server_address::ServerAddress;
use theseus::worlds;
use theseus::worlds::{
    DisplayStatus, ProtocolVersion, ServerPackStatus, ServerStatus, World,
    WorldType, WorldWithInstance,
};

pub fn init<R: Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("worlds")
        .invoke_handler(tauri::generate_handler![
            get_recent_worlds,
            get_instance_worlds,
            get_singleplayer_world,
            set_world_display_status,
            rename_world,
            reset_world_icon,
            backup_world,
            delete_world,
            add_server_to_instance,
            ensure_managed_server_in_instance,
            edit_server_in_instance,
            remove_server_from_instance,
            desync_server,
            get_instance_protocol_version,
            get_server_status,
            start_join_singleplayer_world,
            start_join_server,
        ])
        .build()
}

#[tauri::command]
pub async fn get_recent_worlds<R: Runtime>(
    app_handle: AppHandle<R>,
    limit: usize,
    display_statuses: Option<EnumSet<DisplayStatus>>,
) -> Result<Vec<WorldWithInstance>> {
    let mut result = worlds::get_recent_worlds(
        limit,
        display_statuses.unwrap_or(EnumSet::all()),
    )
    .await?;
    adapt_world_icons(&app_handle, result.iter_mut().map(|w| &mut w.world))
        .await;
    Ok(result)
}

#[tauri::command]
pub async fn get_instance_worlds<R: Runtime>(
    app_handle: AppHandle<R>,
    instance_id: &str,
) -> Result<Vec<World>> {
    let mut result = worlds::get_instance_worlds(instance_id).await?;
    adapt_world_icons(&app_handle, result.iter_mut()).await;
    Ok(result)
}

#[tauri::command]
pub async fn get_singleplayer_world<R: Runtime>(
    app_handle: AppHandle<R>,
    instance: &str,
    world: &str,
) -> Result<World> {
    let mut world = worlds::get_singleplayer_world(instance, world).await?;
    adapt_world_icons(&app_handle, std::iter::once(&mut world)).await;
    Ok(world)
}

async fn adapt_world_icons<'a, R: Runtime>(
    app_handle: &AppHandle<R>,
    worlds: impl IntoIterator<Item = &'a mut World>,
) {
    let worlds = worlds.into_iter().collect::<Vec<_>>();
    let paths = worlds
        .iter()
        .map(|world| match &world.icon {
            Some(Either::Left(icon_path)) => Some(icon_path.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    if paths.iter().all(Option::is_none) {
        return;
    }
    let convert_paths = paths.clone();
    let converted = tokio::task::spawn_blocking(move || {
        convert_paths
            .into_iter()
            .map(|path| path.map(|p| super::utils::tauri_convert_file_src(&p)))
            .collect::<Vec<_>>()
    })
    .await;
    let Ok(converted) = converted else {
        tracing::warn!("Failed to resolve world icon paths");
        return;
    };
    let scope = app_handle.asset_protocol_scope();
    for ((world, icon_path), result) in
        worlds.into_iter().zip(paths).zip(converted)
    {
        let (Some(icon_path), Some(result)) = (icon_path, result) else {
            continue;
        };
        match result {
            Ok(new_url) => {
                world.icon = Some(Either::Right(new_url));
                if !scope.is_allowed(&icon_path)
                    && let Err(e) = scope.allow_file(&icon_path)
                {
                    tracing::warn!(
                        "Failed to allow file access for icon {}: {}",
                        icon_path.display(),
                        e
                    );
                }
            }
            Err(_) => {
                tracing::warn!(
                    "Encountered invalid icon path for world {}: {}",
                    world.name,
                    icon_path.display()
                );
                world.icon = None;
            }
        }
    }
}

#[tauri::command]
pub async fn set_world_display_status(
    instance: &str,
    world_type: WorldType,
    world_id: &str,
    display_status: DisplayStatus,
) -> Result<()> {
    Ok(worlds::set_world_display_status(
        instance,
        world_type,
        world_id,
        display_status,
    )
    .await?)
}

#[tauri::command]
pub async fn rename_world(
    instance: &str,
    world: &str,
    new_name: &str,
) -> Result<()> {
    let instance = get_full_path(instance).await?;
    worlds::rename_world(&instance, world, new_name).await?;
    Ok(())
}

#[tauri::command]
pub async fn reset_world_icon(instance: &str, world: &str) -> Result<()> {
    let instance = get_full_path(instance).await?;
    worlds::reset_world_icon(&instance, world).await?;
    Ok(())
}

#[tauri::command]
pub async fn backup_world(instance: &str, world: &str) -> Result<u64> {
    let instance = get_full_path(instance).await?;
    Ok(worlds::backup_world(&instance, world).await?)
}

#[tauri::command]
pub async fn delete_world(instance: &str, world: &str) -> Result<()> {
    let instance = get_full_path(instance).await?;
    worlds::delete_world(&instance, world).await?;
    Ok(())
}

#[tauri::command]
pub async fn add_server_to_instance(
    instance_id: &str,
    name: String,
    address: String,
    pack_status: ServerPackStatus,
    project_id: Option<String>,
    content_kind: Option<String>,
) -> Result<usize> {
    Ok(worlds::add_server_to_instance(
        instance_id,
        name,
        address,
        pack_status,
        project_id,
        content_kind,
    )
    .await?)
}

#[tauri::command]
pub async fn ensure_managed_server_in_instance(
    instance_id: &str,
    name: String,
    address: String,
) -> Result<()> {
    Ok(
        worlds::ensure_managed_server_in_instance(instance_id, name, address)
            .await?,
    )
}

#[tauri::command]
pub async fn edit_server_in_instance(
    instance_id: &str,
    index: usize,
    name: String,
    address: String,
    pack_status: ServerPackStatus,
) -> Result<()> {
    worlds::edit_server_in_instance(
        instance_id,
        index,
        name,
        address,
        pack_status,
    )
    .await?;
    Ok(())
}

#[tauri::command]
pub async fn remove_server_from_instance(
    instance_id: &str,
    index: usize,
) -> Result<()> {
    worlds::remove_server_from_instance(instance_id, index).await?;
    Ok(())
}

#[tauri::command]
pub async fn desync_server(
    instance_id: &str,
    server_id: &str,
    mode: theseus::instance::DesyncServerMode,
) -> Result<()> {
    Ok(theseus::instance::desync_server(instance_id, server_id, mode).await?)
}

#[tauri::command]
pub async fn get_instance_protocol_version(
    instance_id: &str,
) -> Result<Option<ProtocolVersion>> {
    Ok(worlds::get_instance_protocol_version(instance_id).await?)
}

#[tauri::command]
pub async fn get_server_status(
    address: &str,
    protocol_version: Option<ProtocolVersion>,
) -> Result<ServerStatus> {
    Ok(worlds::get_server_status(address, protocol_version).await?)
}

#[tauri::command]
pub async fn start_join_singleplayer_world(
    instance_id: &str,
    world: String,
) -> Result<ProcessMetadata> {
    let process =
        instance::run(instance_id, QuickPlayType::Singleplayer(world)).await?;

    Ok(process)
}

#[tauri::command]
pub async fn start_join_server(
    instance_id: &str,
    address: &str,
) -> Result<ProcessMetadata> {
    let process = instance::run(
        instance_id,
        QuickPlayType::Server(ServerAddress::Unresolved(address.to_owned())),
    )
    .await?;

    Ok(process)
}
