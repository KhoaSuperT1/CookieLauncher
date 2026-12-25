<script setup lang="ts">
import { ProjectSidebarCreators } from '@modrinth/ui'

import MemberCard from './member-card.vue'
import OrganizationCard from './organization-card.vue'
import type { ProjectCreatorMember, ProjectCreatorOrganization } from './types'

const props = defineProps<{
	organization?: ProjectCreatorOrganization | null
	members: ProjectCreatorMember[]
	orgLink: (slug: string) => string
	userLink: (username: string) => string
}>()
</script>

<template>
	<ProjectSidebarCreators
		:organization="props.organization"
		:members="props.members"
		:org-link="props.orgLink"
		:user-link="props.userLink"
	>
		<template #organization-card="{ organization: org }">
			<OrganizationCard :organization="org" :link="props.orgLink(org.slug)" />
		</template>
		<template #member-card="{ member }">
			<MemberCard
				:member="member"
				:profile-link="props.userLink(member.user.username)"
				:incoming="false"
				:can-friend="false"
			/>
		</template>
	</ProjectSidebarCreators>
</template>
