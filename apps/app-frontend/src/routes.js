import { createRouter, createWebHistory } from 'vue-router'
/**
 * Loads each page when its route is visited.
 */
const router = createRouter({
	history: createWebHistory(),
	routes: [
		{
			path: '/',
			name: 'EditionSelector',
			component: () => import('@/views/EditionSelector.vue'),
			meta: {
				edition: 'selector',
			},
		},
		{
			path: '/java',
			name: 'Home',
			component: () => import('@/features/java-home/pages/JavaPlayView.vue'),
			meta: {
				manualScroll: true,
				edition: 'java',
				fullBleed: true,
			},
		},
		{
			path: '/java/library',
			name: 'Library',
			component: () => import('@/features/library/pages/library-page/index.vue'),
			meta: {
				manualScroll: true,
				edition: 'java',
			},
		},
		{
			path: '/bedrock',
			name: 'Bedrock',
			component: () => import('@/views/bedrock/BedrockLayout.vue'),
			redirect: '/bedrock/play',
			meta: {
				edition: 'bedrock',
			},
			children: [
				{
					path: 'play',
					name: 'BedrockPlay',
					component: () => import('@/views/bedrock/BedrockPlayView.vue'),
				},
				{
					path: 'installations',
					name: 'BedrockInstallations',
					component: () => import('@/views/bedrock/BedrockInstallationsView.vue'),
				},
				{
					path: 'versions',
					name: 'BedrockVersions',
					component: () => import('@/views/bedrock/BedrockVersionsView.vue'),
				},
				{
					path: 'settings',
					name: 'BedrockSettings',
					component: () => import('@/views/bedrock/BedrockSettingsView.vue'),
				},
			],
		},
		{
			path: '/browse/:projectType',
			name: 'Discover content',
			component: () => import('@/features/browse/pages/BrowsePage.vue'),
			meta: {
				saveScroll: true,
				edition: 'java',
			},
		},
		{
			path: '/skins',
			name: 'Skin selector',
			component: () => import('@/pages/Skins.vue'),
			meta: {
				edition: 'java',
			},
		},
		{
			path: '/screenshots',
			name: 'Screenshots',
			component: () => import('@/pages/Screenshots.vue'),
			meta: {
				edition: 'java',
			},
		},
		{
			path: '/user/:user/:projectType?',
			name: 'User',
			component: () => import('@/pages/User.vue'),
			meta: {
				edition: 'java',
			},
		},
		{
			path: '/:projectType(mod|plugin|datapack|resourcepack|shader|modpack)/:id/:rest(.*)*',
			meta: {
				edition: 'java',
			},
			redirect: (to) => {
				const rest = to.params.rest ? `/${[].concat(to.params.rest).join('/')}` : ''
				return { path: `/project/${to.params.id}${rest}`, query: to.query, hash: to.hash }
			},
		},
		{
			path: '/project/:id',
			name: 'Project',
			component: () => import('@/pages/project/Index.vue'),
			props: true,
			meta: {
				edition: 'java',
			},
			children: [
				{
					path: '',
					name: 'Description',
					component: () => import('@/pages/project/Description.vue'),
				},
				{
					path: 'versions',
					name: 'Versions',
					component: () => import('@/pages/project/Versions.vue'),
				},
				{
					path: 'version/:version',
					name: 'Version',
					component: () => import('@/pages/project/Version.vue'),
					props: true,
				},
				{
					path: 'gallery',
					name: 'Gallery',
					component: () => import('@/pages/project/Gallery.vue'),
				},
			],
		},
		{
			path: '/instance/:id',
			name: 'Instance',
			component: () => import('@/pages/instance/layout.vue'),
			meta: {
				edition: 'java',
			},
			children: [
				{
					path: 'worlds',
					name: 'InstanceWorlds',
					component: () => import('@/features/instances/pages/quickplay-page/index.vue'),
				},
				{
					path: 'share',
					name: 'InstanceShare',
					component: () => import('@/pages/instance/share/index.vue'),
				},
				{
					path: '',
					name: 'InstanceContent',
					component: () => import('@/features/instances/pages/ContentPage.vue'),
					meta: {
						saveScroll: true,
						edition: 'java',
					},
				},
				{
					path: 'projects/:type',
					name: 'InstanceContentFilter',
					component: () => import('@/features/instances/pages/ContentPage.vue'),
					meta: {
						saveScroll: true,
						edition: 'java',
					},
				},
				{
					path: 'files',
					name: 'InstanceFiles',
					component: () => import('@/pages/instance/files/index.vue'),
				},
				{
					path: 'screenshots',
					name: 'InstanceScreenshots',
					component: () => import('@/pages/instance/screenshots/index.vue'),
				},
				{
					path: 'logs',
					name: 'InstanceLogs',
					component: () => import('@/pages/instance/logs/index.vue'),
					meta: {
						renderMode: 'fill',
						edition: 'java',
					},
				},
			],
		},
	],
	linkActiveClass: 'router-link-active',
	linkExactActiveClass: 'router-link-exact-active',
})

router.beforeEach((to, from) => {
	if (to.path === '/' && to.query.switch !== '1' && to.query.filter) {
		return { path: '/java/library', query: to.query }
	}
	if (to.path === '/' && to.query.switch !== '1' && from.meta?.edition === 'java') {
		return { path: '/java', query: to.query }
	}
})

export default router
