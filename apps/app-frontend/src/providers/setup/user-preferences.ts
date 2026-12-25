import {
	type AbstractWebNotificationManager,
	type AuthProvider,
	setupUserPreferencesProvider,
} from '@modrinth/ui'

export function setupAppUserPreferencesProvider(
	auth: AuthProvider,
	notificationManager: AbstractWebNotificationManager,
) {
	return setupUserPreferencesProvider({
		auth,
		getPreferences: () => Promise.reject(new Error('Modrinth account sync is disabled')),
		patchPreferences: () => Promise.reject(new Error('Modrinth account sync is disabled')),
		notificationManager,
	})
}
