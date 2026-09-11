import { createClient } from '@supabase/supabase-js'

const url = import.meta.env.VITE_SUPABASE_URL ?? ''
const key = import.meta.env.VITE_SUPABASE_ANON_KEY ?? ''

export const isSupabaseReady =
  Boolean(url && key && url !== 'YOUR_SUPABASE_URL' && key !== 'YOUR_SUPABASE_ANON_KEY')

// createClient() validates its URL synchronously and throws when it isn't a
// real HTTP(S) URL — which crashes the whole app at import time, before any
// isSupabaseReady check ever runs. Fall back to a syntactically valid dummy
// so the module can load; isSupabaseReady gates all actual usage.
export const supabase = createClient(
  isSupabaseReady ? url : 'https://placeholder.supabase.co',
  isSupabaseReady ? key : 'placeholder-anon-key',
  {
    auth: {
      flowType: 'pkce',
      detectSessionInUrl: true,
    },
  }
)
