import { expect, it } from "vitest";
import { mailLayout } from "../mailLayout";

it("preserves a readable letter while hiding optional panes in order", () => {
  for (const width of [800, 1024, 1280, 1500, 1740]) {
    for (const chat of [true, false]) {
      const layout = mailLayout(width, 240, 500, chat, true, false);
      const remaining =
        width -
        Number(chat) * 380 -
        Number(layout.dockSidebar) * 240 -
        (layout.split ? layout.listWidth + 3 : 0);
      expect(layout.chatOnly || remaining >= 520).toBe(true);
      expect(!layout.split || layout.listWidth >= 320).toBe(true);
    }
  }
  expect(mailLayout(800, 240, 500, false, false, false).showList).toBe(true);
  expect(mailLayout(800, 240, 500, false, true, false).showList).toBe(false);
  expect(mailLayout(1280, 240, 500, true, true, false).listWidth).toBe(377);
  expect(mailLayout(1500, 240, 500, false, true, false).listWidth).toBe(500);
});
