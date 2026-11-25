import { readdir, readFile, writeFile } from 'node:fs/promises'
import path from 'node:path'
import { promisify } from 'node:util'
import { brotliCompress, constants, gzip } from 'node:zlib'
import { defineConfig, type Plugin } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'

const target = process.env.SCHOOL_API ?? 'http://127.0.0.1:8000'

/** Writes .br and .gz next to every text file in dist: the server sends those instead of compressing per request. */
function precompress(): Plugin {
  const br = promisify(brotliCompress)
  const gz = promisify(gzip)
  return {
    name: 'precompress',
    apply: 'build',
    async closeBundle() {
      const dir = path.resolve(import.meta.dirname, 'dist')
      const files = (await readdir(dir, { recursive: true })).filter((f) => /\.(js|css|html|svg|json)$/.test(f))
      await Promise.all(
        files.map(async (f) => {
          const file = path.join(dir, f)
          const data = await readFile(file)
          await writeFile(`${file}.br`, await br(data, { params: { [constants.BROTLI_PARAM_QUALITY]: 11 } }))
          await writeFile(`${file}.gz`, await gz(data, { level: 9 }))
        }),
      )
    },
  }
}

export default defineConfig({
  plugins: [react(), tailwindcss(), precompress()],
  resolve: {
    alias: { '@': path.resolve(import.meta.dirname, './src') },
  },
  server: {
    proxy: Object.fromEntries(['/api', '/auth'].map((p) => [p, { target, changeOrigin: target.startsWith('https:') }])),
  },
  build: { outDir: 'dist', emptyOutDir: true, target: 'es2022' },
})
