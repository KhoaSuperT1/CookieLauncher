import cssText from '@modrinth/assets/styles/ace.css?raw'

import ace from './ace-core'

ace['define'](
	'ace/theme/modrinth',
	['require', 'exports', 'module', 'ace/lib/dom'],
	function (require, exports, _module) {
		exports.isDark = false
		exports.cssClass = 'ace-modrinth'
		exports.cssText = cssText

		const dom = require('ace/lib/dom')
		dom.importCssString(exports.cssText, exports.cssClass, false)
	},
)

const ACE_MODE_LOADERS: Record<string, () => Promise<unknown>> = {
	json: () => import('ace-builds/src-noconflict/mode-json'),
	toml: () => import('ace-builds/src-noconflict/mode-toml'),
	yaml: () => import('ace-builds/src-noconflict/mode-yaml'),
	ini: () => import('ace-builds/src-noconflict/mode-ini'),
	properties: () => import('ace-builds/src-noconflict/mode-properties'),
	sh: () => import('ace-builds/src-noconflict/mode-sh'),
	batchfile: () => import('ace-builds/src-noconflict/mode-batchfile'),
	powershell: () => import('ace-builds/src-noconflict/mode-powershell'),
	javascript: () => import('ace-builds/src-noconflict/mode-javascript'),
	typescript: () => import('ace-builds/src-noconflict/mode-typescript'),
	python: () => import('ace-builds/src-noconflict/mode-python'),
	html: () => import('ace-builds/src-noconflict/mode-html'),
	css: () => import('ace-builds/src-noconflict/mode-css'),
	java: () => import('ace-builds/src-noconflict/mode-java'),
	c_cpp: () => import('ace-builds/src-noconflict/mode-c_cpp'),
	rust: () => import('ace-builds/src-noconflict/mode-rust'),
	golang: () => import('ace-builds/src-noconflict/mode-golang'),
	markdown: () => import('ace-builds/src-noconflict/mode-markdown'),
	text: () => import('ace-builds/src-noconflict/mode-text'),
	mclog: () => import('./ace-mode-log'),
	mcfunction: () => import('./ace-mode-mcfunction'),
}

const loadedModes = new Map<string, Promise<void>>()

function isAceModeDefined(lang: string): boolean {
	const moduleId = `ace/mode/${lang}`
	const registry = ace['define'] as {
		modules?: Record<string, unknown>
		payloads?: Record<string, unknown>
	}
	return Boolean(
		(registry.modules &&
			Object.prototype.hasOwnProperty.call(registry.modules, moduleId) &&
			registry.modules[moduleId]) ||
		(registry.payloads &&
			Object.prototype.hasOwnProperty.call(registry.payloads, moduleId) &&
			registry.payloads[moduleId]),
	)
}

function loadModeOnce(mode: string): Promise<void> {
	const existing = loadedModes.get(mode)
	if (existing) return existing
	const promise = ACE_MODE_LOADERS[mode]()
		.then(() => undefined)
		.catch((err) => {
			loadedModes.delete(mode)
			throw err
		})
	loadedModes.set(mode, promise)
	return promise
}

export async function loadAceMode(lang: string): Promise<string> {
	if (
		lang &&
		!Object.prototype.hasOwnProperty.call(ACE_MODE_LOADERS, lang) &&
		isAceModeDefined(lang)
	) {
		return lang
	}
	const normalized =
		lang && Object.prototype.hasOwnProperty.call(ACE_MODE_LOADERS, lang) ? lang : 'text'
	if (normalized === 'mclog' || normalized === 'mcfunction') {
		await loadModeOnce('text')
	}
	await loadModeOnce(normalized)
	return normalized
}
