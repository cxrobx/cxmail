/**
 * A UID names an email only until its folder starts again on the server
 * (gotcha #75). After that the same account, folder and UID are another email,
 * so everything kept in memory under them has to miss.
 */
const runs = new Map<string, number>();
const at = (accountId: string, folder: string) => JSON.stringify([accountId, folder]);

/** The key to keep something about one email under. */
export function messageKey(accountId: string, folder: string, uid: number): string {
  return JSON.stringify([accountId, folder, uid, runs.get(at(accountId, folder)) ?? 0]);
}

export interface FolderPlace {
  accountId: string;
  folder: string;
}

export const FOLDER_STARTED_OVER = "cxmail:folder-started-over";

/** From here on `messageKey` gives new keys for this folder. Tells the window. */
export function noteFolderStartedOver(place: FolderPlace): void {
  const key = at(place.accountId, place.folder);
  runs.set(key, (runs.get(key) ?? 0) + 1);
  window.dispatchEvent(new CustomEvent<FolderPlace>(FOLDER_STARTED_OVER, { detail: place }));
}
