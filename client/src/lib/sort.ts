// Sorting table rows by a column; numbers by value, text by German collation, empty values last.

export interface SortState { key: string; dir: "asc" | "desc" }

export function sortRows<T>(rows: T[], sort: SortState | null, value: (row: T, key: string) => string | number | null | undefined): T[] {
  if (!sort) return rows;
  const sign = sort.dir === "asc" ? 1 : -1;
  return [...rows].sort((a, b) => {
    const x = value(a, sort.key), y = value(b, sort.key);
    const xe = x === null || x === undefined || x === "", ye = y === null || y === undefined || y === "";
    if (xe || ye) return xe === ye ? 0 : xe ? 1 : -1;
    if (typeof x === "number" && typeof y === "number") return (x - y) * sign;
    return String(x).localeCompare(String(y), "de", { numeric: true }) * sign;
  });
}

export function nextSort(current: SortState | null, key: string): SortState {
  return current?.key === key ? { key, dir: current.dir === "asc" ? "desc" : "asc" } : { key, dir: "asc" };
}
