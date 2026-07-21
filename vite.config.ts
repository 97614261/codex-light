import { defineConfig } from 'vite'
import { resolve } from 'node:path'

export default defineConfig({
  base: './',
  build: {
    rollupOptions: {
      // 多页：main = 红绿灯主窗口，stats = 使用统计窗口，push = 手机推送设置
      input: {
        main: resolve(__dirname, 'index.html'),
        stats: resolve(__dirname, 'stats.html'),
        push: resolve(__dirname, 'push.html'),
      },
    },
  },
})
