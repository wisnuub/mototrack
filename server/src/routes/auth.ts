import { Router } from 'express'
import bcrypt from 'bcryptjs'
import { pool } from '../db/pool.js'
import { signToken, requireAuth, type AuthedRequest } from '../middleware/auth.js'

export const authRouter = Router()

interface UserRow {
  id: string
  email: string
  name: string
  avatar: string
  username: string | null
  badges: string[]
  is_admin: boolean
  provider: string
}

const USER_SELECT = `
  select u.id, u.email, u.provider, p.name, p.avatar, p.username, p.badges, p.is_admin
  from users u join profiles p on p.id = u.id
  where u.id = $1
`

function toClientUser(row: UserRow) {
  return {
    id: row.id,
    email: row.email,
    name: row.name,
    avatar: row.avatar,
    username: row.username ?? undefined,
    badges: row.badges ?? [],
    isAdmin: row.is_admin ?? false,
    provider: row.provider,
  }
}

function normalizeUsername(raw: string): string {
  return raw.trim().toLowerCase().replace(/[^a-z0-9_]/g, '')
}

const USERNAME_PATTERN = /^[a-z0-9_]{3,20}$/

authRouter.get('/username-available', async (req, res) => {
  const raw = String(req.query.u ?? '')
  const cleanUsername = normalizeUsername(raw)
  if (!USERNAME_PATTERN.test(cleanUsername)) {
    return res.json({ available: false, reason: 'invalid' })
  }
  const { rows } = await pool.query('select 1 from profiles where username = $1', [cleanUsername])
  res.json({ available: rows.length === 0, reason: rows.length ? 'taken' : undefined })
})

authRouter.post('/signup', async (req, res) => {
  const { name, email, password, username } = req.body ?? {}
  if (!name || !email || !password || !username) {
    return res.status(400).json({ error: 'name, email, password, and username are required' })
  }
  if (password.length < 8) return res.status(400).json({ error: 'Password must be at least 8 characters' })

  const cleanUsername = normalizeUsername(username)
  if (cleanUsername.length < 3 || cleanUsername.length > 20) {
    return res.status(400).json({ error: 'Username must be 3-20 characters (letters, numbers, underscore)' })
  }

  const client = await pool.connect()
  try {
    const existing = await client.query('select id from users where email = $1', [email.toLowerCase()])
    if (existing.rows.length) return res.status(409).json({ error: 'An account with this email already exists' })

    const takenUsername = await client.query('select id from profiles where username = $1', [cleanUsername])
    if (takenUsername.rows.length) return res.status(409).json({ error: 'Username already taken' })

    const passwordHash = await bcrypt.hash(password, 12)
    await client.query('begin')
    const userResult = await client.query(
      `insert into users (email, password_hash, provider) values ($1, $2, 'email') returning id`,
      [email.toLowerCase(), passwordHash]
    )
    const userId = userResult.rows[0].id
    try {
      await client.query(`insert into profiles (id, name, username) values ($1, $2, $3)`, [userId, name, cleanUsername])
    } catch (err: any) {
      if (err?.code === '23505') {
        await client.query('rollback')
        return res.status(409).json({ error: 'Username already taken' })
      }
      throw err
    }
    await client.query('commit')

    const { rows } = await client.query(USER_SELECT, [userId])
    const user = toClientUser(rows[0])
    res.json({ token: signToken(userId, 0), user })
  } catch (err) {
    await client.query('rollback')
    console.error('signup failed', err)
    res.status(500).json({ error: 'Signup failed' })
  } finally {
    client.release()
  }
})

authRouter.post('/signin', async (req, res) => {
  const { email, password } = req.body ?? {}
  if (!email || !password) return res.status(400).json({ error: 'email and password are required' })

  const { rows } = await pool.query('select id, password_hash, token_version from users where email = $1', [email.toLowerCase()])
  const row = rows[0]
  if (!row || !row.password_hash) return res.status(401).json({ error: 'Invalid email or password' })

  const valid = await bcrypt.compare(password, row.password_hash)
  if (!valid) return res.status(401).json({ error: 'Invalid email or password' })

  const banned = await pool.query('select is_banned from profiles where id = $1', [row.id])
  if (banned.rows[0]?.is_banned) return res.status(403).json({ error: 'This account has been banned' })

  const userResult = await pool.query(USER_SELECT, [row.id])
  const user = toClientUser(userResult.rows[0])
  res.json({ token: signToken(row.id, row.token_version), user })
})

authRouter.get('/session', requireAuth, async (req: AuthedRequest, res) => {
  const { rows } = await pool.query(USER_SELECT, [req.userId])
  if (!rows.length) return res.status(404).json({ error: 'User not found' })
  res.json({ user: toClientUser(rows[0]) })
})
