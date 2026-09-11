/** @type {import('tailwindcss').Config} */

// Design tokens. The `bg.*` / `moto.*` groups at the bottom are compatibility
// aliases for pre-token screens and are removed once every panel is migrated.
export default {
  content: ['./index.html', './src/**/*.{js,ts,jsx,tsx}'],
  theme: {
    extend: {
      colors: {
        // ── Surfaces ──────────────────────────────────────────────────────
        // Ascending elevation. Anything that floats above the map uses 3+.
        surface: {
          0: '#08090d',
          1: '#0c0d13',
          2: '#14151d',
          3: '#1c1d27',
          4: '#242531',
          5: '#2e2f3d',
        },

        // ── Hairlines ─────────────────────────────────────────────────────
        line: {
          subtle: 'rgba(255,255,255,0.06)',
          DEFAULT: 'rgba(255,255,255,0.10)',
          strong: 'rgba(255,255,255,0.18)',
        },

        // ── Text ──────────────────────────────────────────────────────────
        ink: {
          hi: '#f5f5f7',
          DEFAULT: '#c7c8d2',
          lo: '#8b8d9c',
          faint: '#5c5e6e',
        },

        // ── Brand accent ──────────────────────────────────────────────────
        accent: {
          DEFAULT: '#ff6b35',
          50: '#fff3ee',
          100: '#ffe3d6',
          200: '#ffc2ac',
          300: '#ff9b77',
          400: '#ff8355',
          500: '#ff6b35',
          600: '#f04e13',
          700: '#c73a0c',
          800: '#9e3010',
          900: '#7f2b12',
          950: '#451206',
          muted: '#ff6b3520',
          amber: '#ffc107',
        },

        // ── Semantic status ───────────────────────────────────────────────
        success: '#30d158',
        warn: '#ffc107',
        caution: '#ffd60a',
        danger: '#ff453a',
        info: '#0a84ff',
        special: '#bf5af2',

        // ── Compatibility aliases (retire in Phase 4) ─────────────────────
        bg: {
          primary: '#0c0d13',
          secondary: '#14151d',
          card: '#1c1d27',
          surface: '#242531',
        },
        moto: {
          green: '#30d158',
          blue: '#0a84ff',
          red: '#ff453a',
          yellow: '#ffd60a',
          purple: '#bf5af2',
        },
      },

      // Semantic radii. Values match the Tailwind defaults already in use, so
      // adopting these is a rename, not a visual change.
      borderRadius: {
        control: '0.75rem', // 12px — buttons, inputs, small chips
        card: '1rem',       // 16px — cards, tiles, panels
        sheet: '1.5rem',    // 24px — bottom sheets, modals
      },

      boxShadow: {
        card: '0 2px 12px rgba(0,0,0,0.35)',
        float: '0 4px 20px rgba(0,0,0,0.45)',
        sheet: '0 -8px 40px rgba(0,0,0,0.55)',
        glow: '0 4px 24px rgba(255,107,53,0.30)',
      },

      fontFamily: {
        sans: ['-apple-system', 'BlinkMacSystemFont', 'SF Pro Display', 'Segoe UI', 'sans-serif'],
      },

      transitionDuration: {
        fast: '120ms',
        base: '200ms',
        slow: '320ms',
      },

      animation: {
        'pulse-dot': 'pulse 2s cubic-bezier(0.4, 0, 0.6, 1) infinite',
        'slide-up': 'slideUp 0.3s ease-out',
        'fade-in': 'fadeIn 0.2s ease-out',
      },
      keyframes: {
        slideUp: {
          '0%': { transform: 'translateY(100%)', opacity: '0' },
          '100%': { transform: 'translateY(0)', opacity: '1' },
        },
        fadeIn: {
          '0%': { opacity: '0' },
          '100%': { opacity: '1' },
        },
      },
    },
  },
  plugins: [],
}
