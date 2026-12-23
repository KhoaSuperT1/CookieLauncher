import { invoke } from '@tauri-apps/api/core'

export function getDefaultAppDirectory(): Promise<string> {
	return invoke('plugin:settings|default_app_directory')
}

export function getSandboxUnavailableReason(): Promise<string | null> {
	return invoke('plugin:settings|settings_sandbox_unavailable_reason')
}

export interface StoreUsage {
	unique_bytes: number
	shared_bytes: number
	unused_cache_bytes: number
	private_copy_bytes: number
	object_count: number
	cache_limit_bytes: number
}

export function getStoreUsage(): Promise<StoreUsage> {
	return invoke<StoreUsage>('plugin:settings|store_usage')
}

export function cleanupStore(): Promise<number> {
	return invoke<number>('plugin:settings|store_cleanup')
}

export function setStoreCacheLimit(bytes: number): Promise<void> {
	return invoke('plugin:settings|store_set_cache_limit', { bytes })
}

/** Replaces the analytics installation ID with a new random one and returns it. */
export function resetAnalyticsInstallationId(): Promise<string> {
	return invoke('plugin:settings|reset_analytics_installation_id')
}
