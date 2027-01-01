import { svelte } from '@sveltejs/vite-plugin-svelte';
import tailwindcss from '@tailwindcss/vite';
import { defineConfig } from 'vite';

export default defineConfig({
	plugins: [tailwindcss(), svelte()],
	server: {
		port: 5173,
		proxy: {
			'/api': 'http://127.0.0.1:3000',
			'/auth': 'http://127.0.0.1:3000',
			'/common': 'http://127.0.0.1:3000'
		}
	}
});
