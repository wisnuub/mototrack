import { Router } from 'express'
import { pool } from '../db/pool.js'
import { requireAuth, type AuthedRequest } from '../middleware/auth.js'

export const profileRouter = Router()

function normalizeUsername(raw: string): string {
  return raw.trim().toLowerCase().replace(/[^a-z0-9_]/g, '')
}

profileRouter.patch('/', requireAuth, async (req: AuthedRequest, res) => {
  const { name, avatar, location } = req.body ?? {}
  if (!name) return res.status(400).json({ error: 'name is required' })
  await pool.query(
    'update profiles set name = $1, avatar = coalesce($2, avatar), location = $3 where id = $4',
    [name, avatar, location ?? null, req.userId]
  )
  res.status(204).end()
})

profileRouter.patch('/username', requireAuth, async (req: AuthedRequest, res) => {
  const { username } = req.body ?? {}
  const cleanUsername = normalizeUsername(username ?? '')
  if (cleanUsername.length < 3 || cleanUsername.length > 20) {
    return res.json({ error: 'Username must be 3-20 characters (letters, numbers, underscore)' })
  }
  try {
    await pool.query('update profiles set username = $1 where id = $2', [cleanUsername, req.userId])
    res.json({ error: null })
  } catch (err: any) {
    if (err?.code === '23505') return res.json({ error: 'Username already taken' })
    console.error('set username failed', err)
    res.status(500).json({ error: 'Failed to save username' })
  }
})

profileRouter.get('/search', requireAuth, async (req: AuthedRequest, res) => {
  const q = String(req.query.q ?? '').trim()
  if (!q) return res.json([])
  const { rows } = await pool.query(
    `select id, name, avatar, username from profiles where username ilike $1 limit 10`,
    [`%${q}%`]
  )
  res.json(rows)
})
