import clsx from 'clsx'
import { Compass, MessageCircle, Route, Wrench, CloudSun } from 'lucide-react'
import type { LucideIcon } from 'lucide-react'
import { useStore } from '../../store/useStore'
import type { TabId } from '../../types'

interface NavItem {
  id: TabId
  label: string
  Icon: LucideIcon
}

const NAV_ITEMS: NavItem[] = [
  { id: 'map',     label: 'Ride',    Icon: Route },
  { id: 'chat',    label: 'Chat',    Icon: MessageCircle },
  { id: 'explore', label: 'Explore', Icon: Compass },
  { id: 'garage',  label: 'Garage',  Icon: Wrench },
  { id: 'weather', label: 'Weather', Icon: CloudSun },
]

interface BottomNavProps {
  active: TabId
  onChange: (tab: TabId) => void
}

export default function BottomNav({ active, onChange }: BottomNavProps) {
  const chatUnread = useStore(s => s.conversations.reduce((n, c) => n + c.unreadCount, 0))

  return (
    <nav className="flex-shrink-0 bg-surface-2 border-t border-line px-2 pb-safe">
      <div className="flex">
        {NAV_ITEMS.map(({ id, label, Icon }) => {
          const isActive = id === active
          const badge = id === 'chat' && chatUnread > 0 ? chatUnread : 0
          return (
            <button
              key={id}
              onClick={() => onChange(id)}
              aria-current={isActive ? 'page' : undefined}
              className={clsx(
                'flex-1 flex flex-col items-center py-2.5 relative',
                'transition-colors duration-fast',
                isActive ? 'text-accent' : 'text-ink-faint hover:text-ink-lo',
              )}
            >
              <span className="relative inline-flex">
                <Icon size={22} strokeWidth={isActive ? 2.4 : 2} />
                {badge > 0 && (
                  <span className="absolute -top-1.5 -right-2.5 min-w-[16px] h-4 bg-accent rounded-full text-white text-[9px] font-bold flex items-center justify-center px-1">
                    {badge > 9 ? '9+' : badge}
                  </span>
                )}
              </span>
              <span className="text-[10px] font-semibold mt-1">{label}</span>
              {isActive && <span className="absolute bottom-0 w-8 h-0.5 bg-accent rounded-full" />}
            </button>
          )
        })}
      </div>
    </nav>
  )
}
