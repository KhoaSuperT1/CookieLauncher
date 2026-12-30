const trimTrailingSlash = (url: string) => url.replace(/\/$/, '')

const siteUrl = trimTrailingSlash(import.meta.env.MODRINTH_URL || 'https://modrinth.com')
const labrinthBaseUrl = trimTrailingSlash(
	import.meta.env.MODRINTH_API_BASE_URL || 'https://api.modrinth.com',
)
const archonBaseUrl = trimTrailingSlash(
	import.meta.env.MODRINTH_ARCHON_BASE_URL || 'https://archon.modrinth.com',
)
const sharedInstancesBaseUrl = trimTrailingSlash(
	import.meta.env.SHARED_INSTANCES_API_BASE_URL || 'https://shared-instances.modrinth.com',
)

export const config = {
	siteUrl,
	stripePublishableKey: import.meta.env.VITE_STRIPE_PUBLISHABLE_KEY || '',
	discordBannerCappyUrl: (import.meta.env.VITE_DISCORD_BANNER_CAPPY_URL || '').trim(),
	discordBannerFuriousUrl: (import.meta.env.VITE_DISCORD_BANNER_FURIOUS_URL || '').trim(),
	featuredBanner3Url: (import.meta.env.VITE_FEATURED_BANNER_3_URL || '').trim(),
	labrinthBaseUrl,
	archonBaseUrl,
	sharedInstancesBaseUrl,
}
