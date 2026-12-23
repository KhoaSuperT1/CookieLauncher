import { invoke } from '@tauri-apps/api/core'
import { getCurrentWebview } from '@tauri-apps/api/webview'

export function setAppZoom(percentage: number): Promise<void> {
	return getCurrentWebview().setZoom(percentage / 100)
}

export function showMainWindow(): Promise<void> {
	return invoke('show_window')
}
