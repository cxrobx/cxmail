/** Temporary layout constraints must never become persisted user preferences. */
export function mailLayout(
  width: number,
  sidebar: number,
  list: number,
  chat: boolean,
  selected: boolean,
  full: boolean,
) {
  const minReader = 520;
  const minList = 320;
  const divider = 3;
  const available = width - (chat ? 380 : 0);
  const split = !full && available >= minList + divider + minReader;
  const dockSidebar =
    available >= sidebar + (full ? 700 : minReader + minList + divider);
  const content = available - (dockSidebar ? sidebar : 0);
  const chatOnly = chat && available < minReader;
  const listWidth = split
    ? Math.max(minList, Math.min(list, content - divider - minReader))
    : content;
  return {
    dockSidebar,
    split,
    listWidth,
    chatOnly,
    showList: !chatOnly && (split || !selected),
    showReader: !chatOnly && (split || selected),
  };
}
