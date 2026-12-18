export const MAX_SEARCH_HISTORY = 15;
export const SEARCH_HISTORY_SETTING_KEY = "search-history";

export function parseSearchHistory(raw: string | null | undefined): string[] {
  if (!raw) return [];
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const result: string[] = [];
    for (const value of parsed) {
      if (typeof value !== "string") continue;
      const query = value.trim();
      if (!query || result.includes(query)) continue;
      result.push(query);
      if (result.length >= MAX_SEARCH_HISTORY) break;
    }
    return result;
  } catch {
    return [];
  }
}

export function addSearchHistory(history: string[], query: string): string[] {
  const normalized = query.trim();
  if (!normalized) return history;
  return [normalized, ...history.filter(item => item !== normalized)].slice(0, MAX_SEARCH_HISTORY);
}

export function removeSearchHistory(history: string[], query: string): string[] {
  return history.filter(item => item !== query);
}
