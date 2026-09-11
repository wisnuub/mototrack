import clsx from 'clsx'

export type StatSize = 'sm' | 'md' | 'lg'

const VALUE_SIZES: Record<StatSize, string> = {
  sm: 'text-sm',
  md: 'text-lg',
  lg: 'text-2xl',
}

interface StatProps {
  label: string
  value: string | number
  unit?: string
  tone?: 'default' | 'accent' | 'success' | 'danger'
  size?: StatSize
  align?: 'left' | 'center'
  className?: string
}

const TONES = {
  default: 'text-ink-hi',
  accent: 'text-accent',
  success: 'text-success',
  danger: 'text-danger',
}

export default function Stat({
  label,
  value,
  unit,
  tone = 'default',
  size = 'md',
  align = 'center',
  className,
}: StatProps) {
  return (
    <div className={clsx(align === 'center' ? 'text-center' : 'text-left', className)}>
      <p className={clsx('font-bold leading-none tabular-nums', VALUE_SIZES[size], TONES[tone])}>
        {value}
        {unit && <span className="text-ink-faint text-xs font-normal ml-1">{unit}</span>}
      </p>
      <p className="text-ink-faint text-xs mt-1">{label}</p>
    </div>
  )
}
