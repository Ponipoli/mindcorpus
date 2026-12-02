import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'
import fs from 'node:fs'
import path from 'node:path'

// In `vite dev` outside Tauri, read the local API port/token so the UI can run in a normal browser.
function devApi(command: string) {
  if (command !== 'serve') return { port: '', token: '' }
  const dir = process.env.MINDCORPUS_DATA || path.join(process.env.LOCALAPPDATA || '', 'Mindcorpus')
  try {
    return {
      port: fs.readFileSync(path.join(dir, 'api_port'), 'utf8').trim(),
      token: fs.readFileSync(path.join(dir, 'api_token'), 'utf8').trim(),
    }
  } catch {
    return { port: '', token: '' }
  }
}

export default defineConfig(({ command }) => {
  const api = devApi(command)
  return {
    plugins: [react(), tailwindcss()],
    clearScreen: false,
    server: { port: 5173, strictPort: true },
    define: {
      __DEV_API_PORT__: JSON.stringify(api.port),
      __DEV_API_TOKEN__: JSON.stringify(api.token),
    },
    build: { chunkSizeWarningLimit: 2000 },
  }
})
