import type { InvitePlayersSearchUser, InvitePlayersUser } from '@modrinth/ui'
import { computed, type Ref } from 'vue'

import type { ShareRow } from './shared-instance-share-types'

export function useSharedInstanceInviteCandidates(_options: {
	rows: Ref<ShareRow[]>
	currentUserId: Ref<string | null>
	isSignedIn: Ref<boolean>
	actionsLocked: Ref<boolean>
}) {
	const inviteFriends = computed<InvitePlayersUser[]>(() => [])

	async function search(_query: string): Promise<InvitePlayersSearchUser[]> {
		return []
	}

	async function requestFriend(_user: InvitePlayersUser): Promise<void> {}

	return { inviteFriends, search, requestFriend }
}
