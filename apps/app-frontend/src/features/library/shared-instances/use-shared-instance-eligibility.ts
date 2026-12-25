import { useQuery } from '@tanstack/vue-query'
import { computed } from 'vue'

import { instanceKeys } from '@/features/instances/queries'

export function useSharedInstanceEligibility() {
	const eligibilityQuery = useQuery({
		queryKey: instanceKeys.sharedEligibility(null),
		queryFn: async () => false,
		enabled: false,
		retry: false,
		staleTime: Infinity,
		refetchOnWindowFocus: false,
		refetchOnReconnect: false,
	})
	const currentUserCanUseSharedInstances = computed(() => false)

	return { eligibilityQuery, currentUserCanUseSharedInstances }
}
