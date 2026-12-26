export interface GithubUpdateInfo {
	current_version: string
	latest_version: string
	tag_name: string
	release_name: string
	release_notes: string
	release_url: string
	published_at: string | null
	asset_name: string
	asset_size: number
	download_url: string
	checksum_url: string | null
	is_installer: boolean
}

export interface GithubUpdateCheckResult {
	update_available: boolean
	skipped: boolean
	skipped_version: string | null
	current_version: string
	update: GithubUpdateInfo | null
}

export interface GithubUpdateProgressEvent {
	stage: string
	downloaded_bytes: number
	total_bytes: number | null
	percent: number
	speed_bps: number
}
