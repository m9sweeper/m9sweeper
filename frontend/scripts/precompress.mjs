import { readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { extname, join } from 'node:path';
import { brotliCompressSync, constants, gzipSync } from 'node:zlib';

const BUILD_DIR = 'dist';
const COMPRESSIBLE = new Set(['.html', '.js', '.css', '.svg', '.json', '.txt', '.xml', '.webmanifest']);

let count = 0;

function walk(dir) {
	for (const entry of readdirSync(dir)) {
		const full = join(dir, entry);
		const st = statSync(full);
		if (st.isDirectory()) {
			walk(full);
		} else if (COMPRESSIBLE.has(extname(full)) && st.size >= 256) {
			const raw = readFileSync(full);
			const br = brotliCompressSync(raw, {
				params: { [constants.BROTLI_PARAM_QUALITY]: 11 }
			});
			const gz = gzipSync(raw, { level: 9 });
			writeFileSync(`${full}.br`, br);
			writeFileSync(`${full}.gz`, gz);
			count++;
		}
	}
}

walk(BUILD_DIR);
console.log(`Pre-compressed ${count} static asset(s) (.br + .gz) in ${BUILD_DIR}/`);
