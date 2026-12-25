export type ModrinthCredentials = {
	session: string
	expires: string
	user_id: string
	active: boolean
}

export type ModrinthAuthFlow = 'sign-in' | 'sign-up'

export type ModrinthSessionValidationResult = 'valid' | 'invalid' | 'unknown'

export function login(
	_flow: ModrinthAuthFlow = 'sign-in',
	_addAccount = false,
): Promise<ModrinthCredentials | null> {
	return Promise.resolve(null)
}

export function logout(): Promise<void> {
	return Promise.resolve()
}

export function get(): Promise<ModrinthCredentials | null> {
	return Promise.resolve(null)
}

export function getAll(): Promise<ModrinthCredentials[]> {
	return Promise.resolve([])
}

export function setActive(_userId: string): Promise<void> {
	return Promise.resolve()
}

export function removeUser(
	_userId: string,
	_initialSessionValidationFailed = false,
): Promise<void> {
	return Promise.resolve()
}

export function cancelLogin(): Promise<void> {
	return Promise.resolve()
}

export function reportSessionValidation(_result: ModrinthSessionValidationResult): Promise<void> {
	return Promise.resolve()
}
