import { type AuthProvider, provideAuth } from '@modrinth/ui'
import { computed, ref } from 'vue'

export function setupAuthProvider(): AuthProvider {
	const authProvider: AuthProvider = {
		session_token: ref(null),
		user: ref(null),
		isReady: computed(() => true),
		requestSignIn: () => {},
	}

	provideAuth(authProvider)
	return authProvider
}
