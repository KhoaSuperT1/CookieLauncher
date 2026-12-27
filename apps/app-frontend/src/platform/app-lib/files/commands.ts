import { type Channel, invoke } from '@tauri-apps/api/core'

export interface ExternalFileFilter {
	name: string
	extensions: string[]
}

export interface ExternalFileRequest {
	url: string
	headers: Record<string, string>
}

export interface ExternalFileProgress {
	stage: 'waiting' | 'downloading' | 'saving'
	downloadedBytes: number
	totalBytes: number | null
}

export interface ExternalFileError {
	message?: string
	statusCode?: number
}

export function selectExternal(
	filename: string,
	filter: ExternalFileFilter | null,
): Promise<string | null> {
	return invoke('plugin:files|files_select_external', { filename, filter })
}

export function saveExternal(
	saveId: string,
	request: ExternalFileRequest,
	onProgress: Channel<ExternalFileProgress>,
): Promise<string> {
	return invoke('plugin:files|files_save_external', { saveId, request, onProgress })
}

export function releaseExternal(saveId: string): Promise<void> {
	return invoke('plugin:files|files_release_external', { saveId })
}

export interface LocalFileInfo {
	name: string
	size: number
}

export interface LocalUploadRequest {
	url: string
	headers: Record<string, string>
	path: string
	fileName?: string
	multipartField?: string
}

export interface LocalUploadProgress {
	loaded: number
	total: number
}

export interface LocalUploadResponse {
	status: number
	body: string
}

export function getLocalFileInfo(path: string): Promise<LocalFileInfo> {
	return invoke('plugin:files|file_local_info', { path })
}

export function uploadLocal(
	uploadId: string,
	request: LocalUploadRequest,
	onProgress: Channel<LocalUploadProgress>,
): Promise<LocalUploadResponse> {
	return invoke('plugin:files|file_upload_local', { uploadId, request, onProgress })
}

export function cancelLocalUpload(uploadId: string): Promise<void> {
	return invoke('plugin:files|file_cancel_local_upload', { uploadId })
}

export function listInstanceFiles<T>(instanceId: string, path: string): Promise<T> {
	return invoke('plugin:files|file_list', { instanceId, path })
}

export function writeInstanceFile(
	instanceId: string,
	path: string,
	bytes: Uint8Array | ArrayBuffer | number[],
	createOnly = false,
): Promise<void> {
	const payload = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes)
	return invoke('plugin:files|file_write', payload, {
		headers: {
			'x-instance-id': encodeURIComponent(instanceId),
			'x-path': encodeURIComponent(path),
			'x-create-only': createOnly ? '1' : '0',
		},
	})
}

export function createInstanceDirectory(instanceId: string, path: string): Promise<void> {
	return invoke('plugin:files|file_create_directory', { instanceId, path })
}

export function renameInstanceFile(
	instanceId: string,
	source: string,
	destination: string,
): Promise<void> {
	return invoke('plugin:files|file_rename', { instanceId, source, destination })
}

export function deleteInstanceFile(
	instanceId: string,
	path: string,
	recursive: boolean,
): Promise<void> {
	return invoke('plugin:files|file_delete', { instanceId, path, recursive })
}

export function readInstanceFile(instanceId: string, path: string): Promise<ArrayBuffer> {
	return invoke<ArrayBuffer>('plugin:files|file_read', { instanceId, path })
}

export function saveInstanceFileAs(instanceId: string, filePath: string): Promise<void> {
	return invoke('plugin:files|file_save_as', { instanceId, filePath })
}

export function extractInstanceZip(
	instanceId: string,
	filePath: string,
	overrideConflicts: boolean,
	dryRun: boolean,
): Promise<unknown> {
	return invoke('plugin:files|file_extract_zip', {
		instanceId,
		filePath,
		overrideConflicts,
		dryRun,
	})
}
