import clsx from 'clsx'
import type { HTMLAttributes } from 'react'

export type CardVariant = 'default' | 'raised' | 'glass' | 'accent'

const VARIANTS: Record<CardVariant, string> = {
  default: 'bg-surface-3 border border-line-subtle',
  raised: 'bg-surface-4 border border-line shadow-card',
  glass: 'bg-surface-1/90 backdrop-blur-md border border-line shadow-float',
  accent: 'bg-accent/10 border border-accent/30',
}

interface CardProps extends HTMLAttributes<HTMLDivElement> {
  variant?: CardVariant
  padded?: boolean
}

export default function Card({
  variant = 'default',
  padded = true,
  className,
  children,
  ...rest
}: CardProps) {
  return (
    <div
      className={clsx('rounded-card', VARIANTS[variant], padded && 'p-4', className)}
      {...rest}
    >
      {children}
    </div>
  )
}
