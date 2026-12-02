import { Hono } from 'hono';
import { cors } from 'hono/cors';
import type { AppEnv } from './types';
import authRoutes from './routes/auth';
import syncRoutes from './routes/sync';
import attachmentRoutes from './routes/attachments';

const app = new Hono<AppEnv>();

app.use(
  '*',
  cors({
    origin: '*',
    allowMethods: ['GET', 'POST', 'PUT', 'DELETE', 'HEAD', 'OPTIONS'],
    allowHeaders: ['Authorization', 'Content-Type'],
    exposeHeaders: ['Content-Length', 'ETag'],
  }),
);

app.onError((err, c) => {
  console.error('Unhandled sync-api error:', err);
  return c.json({ error: 'Internal server error' }, 500);
});

app.get('/health', (c) => {
  return c.json({
    ok: true,
    service: 'mynote-sync-api',
  });
});

app.route('/auth', authRoutes);
app.route('/sync', syncRoutes);
app.route('/attachments', attachmentRoutes);

export default app;
