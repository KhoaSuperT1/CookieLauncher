import { invoke } from '@tauri-apps/api/core'

export interface MinecraftCredential {
	profile: {
		id: string
		name: string
	}
	access_token: string
	refresh_token: string
	expires: string
	active: boolean
	is_offline?: boolean
}

export async function checkReachable(): Promise<void> {
	await invoke('plugin:auth|check_reachable')
}

export async function loginMicrosoft(): Promise<MinecraftCredential | null> {
	return await invoke('plugin:auth|login')
}

export async function loginOffline(username: string): Promise<MinecraftCredential> {
	return await invoke('plugin:auth|login_offline', { username })
}

export async function getDefaultUser(): Promise<string | undefined> {
	return await invoke('plugin:auth|get_default_user')
}

export async function setDefaultUser(user: string): Promise<void> {
	await invoke('plugin:auth|set_default_user', { user })
}

export async function removeUser(user: string): Promise<void> {
	await invoke('plugin:auth|remove_user', { user })
}

export async function getUsers(): Promise<MinecraftCredential[]> {
	return await invoke('plugin:auth|get_users')
}
