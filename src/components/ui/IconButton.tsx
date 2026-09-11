import clsx from 'clsx'
import type { ButtonHTMLAttributes, ReactNode } from 'react'

export type IconButtonVariant = 'float' | 'solid' | 'accent' | 'danger'
export type IconButtonSize = 'sm' | 'md' | 'lg'

// `float` is the map-overlay treatment: dark glass instead of the white
// Google-style circles, so controls sit in the app's palette rather than
// fighting it.
const VARIANTS: Record<IconButtonVariant, string> = {
  float: 'bg-surface-2/90 backdrop-blur-md text-ink-hi border border-line shadow-float hover:bg-surface-3/90',
  solid: 'bg-surface-3 text-ink-hi border border-line hover:border-line-strong',
  accent: 'bg-accent text-white shadow-glow hover:bg-accent-400',
  danger: 'bg-danger text-white hover:brightness-110',
}

const SIZES: Record<IconButtonSize, string> = {
  sm: 'w-9 h-9',
  md: 'w-11 h-11',
  lg: 'w-14 h-14',
}

interface IconButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: IconButtonVariant
  size?: IconButtonSize
  icon: ReactNode
  label: string
}

export default function IconButton({
  variant = 'float',
  size = 'md',
  icon,
  label,
  className,
  ...rest
}: IconButtonProps) {
  return (
    <button
      aria-label={label}
      title={label}
      className={clsx(
        'inline-flex items-center justify-center rounded-full flex-shrink-0',
        'transition-all duration-fast active:scale-90',
        'disabled:opacity-40 disabled:pointer-events-none',
        VARIANTS[variant],
        SIZES[size],
        className,
      )}
      {...rest}
    >
      {icon}
    </button>
  )
}
