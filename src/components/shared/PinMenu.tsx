import type { ReactElement } from "react";
import * as ContextMenu from "@radix-ui/react-context-menu";
import { Pin as PinIcon, PinOff } from "lucide-react";
import { pinKey, useMailPreferences, type Pin } from "@/stores/mailPreferences";

const row =
  "flex w-full items-center gap-2 px-3 py-1.5 text-sm text-content-secondary outline-none";

function usePin(pin: Pin) {
  const key = pinKey(pin);
  const pinned = useMailPreferences((s) => s.pins.some((p) => pinKey(p) === key));
  const toggle = useMailPreferences((s) => s.toggle);
  const Icon = pinned ? PinOff : PinIcon;
  return {
    toggle: () => toggle(pin),
    content: (
      <>
        <Icon className="h-3.5 w-3.5" />
        {pinned ? "Unpin" : "Pin to top"}
      </>
    ),
  };
}

/** The pin entry for a row that already has a right-click menu of its own.
 *  Those menus close on any click, so this only has to toggle. */
export function PinMenuItem({ pin }: { pin: Pin }) {
  const { toggle, content } = usePin(pin);
  return (
    <button onClick={toggle} className={`${row} hover:bg-surface hover:text-content`}>
      {content}
    </button>
  );
}

/** A right-click menu for a sidebar row whose only entry is the pin. */
export function PinContextMenu({ pin, children }: { pin: Pin; children: ReactElement }) {
  const { toggle, content } = usePin(pin);
  return (
    <ContextMenu.Root>
      <ContextMenu.Trigger asChild>{children}</ContextMenu.Trigger>
      <ContextMenu.Portal>
        <ContextMenu.Content className="z-50 min-w-[160px] rounded-md border border-border bg-elevated py-1 shadow-lg">
          <ContextMenu.Item
            onSelect={toggle}
            className={`${row} cursor-default data-[highlighted]:bg-surface data-[highlighted]:text-content`}
          >
            {content}
          </ContextMenu.Item>
        </ContextMenu.Content>
      </ContextMenu.Portal>
    </ContextMenu.Root>
  );
}
