import type { Request, Response, NextFunction } from 'express'
import jwt from 'jsonwebtoken'
import { pool } from '../db/pool.js'

const JWT_SECRET = process.env.JWT_SECRET!

export interface AuthedRequest extends Request {
  userId?: string
}

interface TokenPayload {
  sub: string
  tokenVersion: number
}

export function signToken(userId: string, tokenVersion: number): string {
  const payload: TokenPayload = { sub: userId, tokenVersion }
  return jwt.sign(payload, JWT_SECRET, { expiresIn: '30d' })
}

export function verifyTokenString(token: string): TokenPayload {
  return jwt.verify(token, JWT_SECRET) as TokenPayload
}

// Verifies the JWT AND checks token_version against the DB, so a banned
// user or a password change immediately invalidates all previously
// issued tokens instead of waiting for natural expiry.
export async function requireAuth(req: AuthedRequest, res: Response, next: NextFunction) {
  const header = req.headers.authorization
  const token = header?.startsWith('Bearer ') ? header.slice(7) : null
  if (!token) return res.status(401).json({ error: 'Not authenticated' })

  try {
    const payload = verifyTokenString(token)
    const { rows } = await pool.query('select token_version from users where id = $1', [payload.sub])
    if (!rows.length || rows[0].token_version !== payload.tokenVersion) {
      return res.status(401).json({ error: 'Session expired' })
    }
    req.userId = payload.sub
    next()
  } catch {
    return res.status(401).json({ error: 'Invalid token' })
  }
}

export async function requireAdmin(req: AuthedRequest, res: Response, next: NextFunction) {
  const { rows } = await pool.query('select is_admin from profiles where id = $1', [req.userId])
  if (!rows.length || !rows[0].is_admin) return res.status(403).json({ error: 'Admin only' })
  next()
}
