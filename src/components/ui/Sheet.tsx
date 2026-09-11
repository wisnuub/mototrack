import { useEffect } from 'react'
import clsx from 'clsx'
import type { ReactNode } from 'react'

interface SheetProps {
  onClose: () => void
  title?: string
  subtitle?: string
  /** Rendered left of the title — typically a back button. */
  leading?: ReactNode
  /** Disables backdrop-click and Escape dismissal for destructive flows. */
  dismissible?: boolean
  className?: string
  children: ReactNode
}

export default function Sheet({
  onClose,
  title,
  subtitle,
  leading,
  dismissible = true,
  className,
  children,
}: SheetProps) {
  useEffect(() => {
    if (!dismissible) return
    const onKey = (e: KeyboardEvent) => { if (e.key === 'Escape') onClose() }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [dismissible, onClose])

  return (
    <div className="fixed inset-0 z-30 flex items-end justify-center">
      <div
        className="absolute inset-0 bg-surface-0/80 backdrop-blur-sm animate-fade-in"
        onClick={dismissible ? onClose : undefined}
      />
      <div
        role="dialog"
        aria-modal="true"
        aria-label={title}
        className={clsx(
          'relative w-full max-w-lg bg-surface-2 rounded-t-sheet shadow-sheet animate-slide-up',
          'max-h-[92dvh] overflow-y-auto no-scrollbar',
          className,
        )}
      >
        {/* Grabber */}
        <div className="flex justify-center pt-3 pb-1">
          <span className="w-10 h-1 rounded-full bg-line-strong" />
        </div>

        {(title || leading) && (
          <div className="flex items-center gap-3 px-6 pt-2 pb-4">
            {leading}
            <div className="min-w-0">
              {title && <h2 className="text-ink-hi font-bold text-lg leading-tight">{title}</h2>}
              {subtitle && <p className="text-ink-lo text-sm mt-0.5">{subtitle}</p>}
            </div>
          </div>
        )}

        {children}
      </div>
    </div>
  )
}
