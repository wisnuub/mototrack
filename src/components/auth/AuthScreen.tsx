import { useState, useEffect } from 'react'
import { useStore } from '../../store/useStore'
import { dbCheckUsernameAvailable } from '../../lib/db'

type Mode = 'login' | 'signup'
type UsernameStatus = 'idle' | 'checking' | 'available' | 'taken' | 'invalid'

const USERNAME_PATTERN = /^[a-zA-Z0-9_]{3,20}$/

export default function AuthScreen() {
  const [mode, setMode] = useState<Mode>('login')
  const [name, setName] = useState('')
  const [username, setUsername] = useState('')
  const [usernameStatus, setUsernameStatus] = useState<UsernameStatus>('idle')
  const [email, setEmail] = useState('')
  const [password, setPassword] = useState('')
  const [error, setError] = useState('')

  const { signIn, signUp, isAuthLoading } = useStore()

  // Debounced username availability check — waits until the user stops
  // typing for 2s, then checks format (letters/numbers/underscore only,
  // 3-20 chars) and, if valid, whether it's already taken.
  useEffect(() => {
    if (mode !== 'signup' || !username) { setUsernameStatus('idle'); return }
    if (!USERNAME_PATTERN.test(username)) { setUsernameStatus('invalid'); return }
    setUsernameStatus('checking')
    const t = setTimeout(() => {
      dbCheckUsernameAvailable(username)
        .then(res => setUsernameStatus(res.available ? 'available' : res.reason === 'taken' ? 'taken' : 'invalid'))
        .catch(() => setUsernameStatus('idle'))
    }, 2000)
    return () => clearTimeout(t)
  }, [username, mode])

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault()
    setError('')
    try {
      if (mode === 'login') {
        await signIn(email, password)
      } else {
        if (!name.trim()) { setError('Name is required'); return }
        if (usernameStatus !== 'available') { setError('Please choose an available username'); return }
        await signUp(name, email, password, username.trim().toLowerCase())
      }
    } catch (e: any) {
      setError(e?.message ?? 'Something went wrong. Please try again.')
    }
  }

  return (
    <div className="min-h-screen bg-bg-primary flex flex-col">
      {/* Hero */}
      <div className="flex-1 flex flex-col items-center justify-center px-6 pt-16 pb-8">
        <div className="text-6xl mb-4">🏍️</div>
        <h1 className="text-3xl font-bold text-white tracking-tight mb-1">MotoTrack</h1>
        <p className="text-gray-400 text-sm text-center">Ride together. Anywhere.</p>

        <div className="w-full max-w-sm mt-10">
          {/* Tab switcher */}
          <div className="flex bg-bg-card rounded-xl p-1 mb-6">
            <button
              className={`flex-1 py-2 rounded-lg text-sm font-semibold transition-all ${mode === 'login' ? 'bg-accent text-white' : 'text-gray-400'}`}
              onClick={() => { setMode('login'); setError('') }}
            >
              Sign In
            </button>
            <button
              className={`flex-1 py-2 rounded-lg text-sm font-semibold transition-all ${mode === 'signup' ? 'bg-accent text-white' : 'text-gray-400'}`}
              onClick={() => { setMode('signup'); setError('') }}
            >
              Create Account
            </button>
          </div>

          <form onSubmit={handleSubmit} className="space-y-3">
            {mode === 'signup' && (
              <>
                <div>
                  <label className="text-xs text-gray-400 mb-1 block">Full Name</label>
                  <input
                    type="text"
                    value={name}
                    onChange={e => setName(e.target.value)}
                    placeholder="Your name"
                    className="w-full bg-bg-card border border-white/10 rounded-xl px-4 py-3 text-white placeholder-gray-500 focus:outline-none focus:border-accent text-sm"
                  />
                </div>
                <div>
                  <label className="text-xs text-gray-400 mb-1 block">Username</label>
                  <div className={`flex items-center bg-bg-card border rounded-xl px-4 focus-within:border-accent ${
                    usernameStatus === 'taken' || usernameStatus === 'invalid' ? 'border-red-500/50' : 'border-white/10'
                  }`}>
                    <span className="text-gray-500 text-sm">@</span>
                    <input
                      type="text"
                      value={username}
                      onChange={e => setUsername(e.target.value.replace(/\s/g, ''))}
                      placeholder="username"
                      maxLength={20}
                      className="w-full bg-transparent px-1.5 py-3 text-white placeholder-gray-500 focus:outline-none text-sm"
                    />
                    {usernameStatus === 'checking' && <span className="w-3.5 h-3.5 border-2 border-gray-500 border-t-white rounded-full animate-spin flex-shrink-0" />}
                    {usernameStatus === 'available' && <span className="text-green-400 text-sm flex-shrink-0">✓</span>}
                    {(usernameStatus === 'taken' || usernameStatus === 'invalid') && <span className="text-red-400 text-sm flex-shrink-0">✕</span>}
                  </div>
                  {usernameStatus === 'taken' && <p className="text-red-400 text-xs mt-1">Username already taken</p>}
                  {usernameStatus === 'invalid' && username.length > 0 && (
                    <p className="text-red-400 text-xs mt-1">3-20 characters — letters, numbers, and underscore only</p>
                  )}
                </div>
              </>
            )}
            <div>
              <label className="text-xs text-gray-400 mb-1 block">Email</label>
              <input
                type="email"
                value={email}
                onChange={e => setEmail(e.target.value)}
                placeholder="you@example.com"
                required
                className="w-full bg-bg-card border border-white/10 rounded-xl px-4 py-3 text-white placeholder-gray-500 focus:outline-none focus:border-accent text-sm"
              />
            </div>
            <div>
              <label className="text-xs text-gray-400 mb-1 block">Password</label>
              <input
                type="password"
                value={password}
                onChange={e => setPassword(e.target.value)}
                placeholder="••••••••"
                required
                minLength={8}
                className="w-full bg-bg-card border border-white/10 rounded-xl px-4 py-3 text-white placeholder-gray-500 focus:outline-none focus:border-accent text-sm"
              />
            </div>

            {error && (
              <p className="text-red-400 text-xs bg-red-400/10 rounded-lg px-3 py-2">{error}</p>
            )}

            <button
              type="submit"
              disabled={isAuthLoading || (mode === 'signup' && usernameStatus !== 'available')}
              className="w-full bg-accent hover:bg-orange-500 text-white font-semibold py-3 rounded-xl transition-colors disabled:opacity-60 text-sm mt-2"
            >
              {isAuthLoading ? (
                <span className="flex items-center justify-center gap-2">
                  <span className="w-4 h-4 border-2 border-white/30 border-t-white rounded-full animate-spin" />
                  {mode === 'login' ? 'Signing in…' : 'Creating account…'}
                </span>
              ) : (
                mode === 'login' ? 'Sign In' : 'Create Account'
              )}
            </button>
          </form>

          {mode === 'login' && (
            <p className="text-center text-gray-500 text-xs mt-4">
              Don't have an account?{' '}
              <button className="text-accent font-medium" onClick={() => setMode('signup')}>
                Sign up free
              </button>
            </p>
          )}
        </div>
      </div>

      {/* Features */}
      <div className="px-6 pb-10">
        <div className="grid grid-cols-3 gap-3 max-w-sm mx-auto">
          {[
            { icon: '📍', label: 'Live tracking' },
            { icon: '🗺️', label: 'Route sharing' },
            { icon: '🔧', label: 'Maintenance log' },
          ].map(f => (
            <div key={f.label} className="bg-bg-card rounded-xl p-3 text-center">
              <div className="text-2xl mb-1">{f.icon}</div>
              <div className="text-xs text-gray-400">{f.label}</div>
            </div>
          ))}
        </div>
      </div>
    </div>
  )
}
