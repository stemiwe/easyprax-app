<script lang="ts">
  import { nextSort, type SortState } from "../sort";
  // title: the full name of a shortened label ("Sitz." → "Sitzungen"), shown on hover and read out.
  let { sort = $bindable(null), key, label, num = false, title = "" }: { sort?: SortState | null; key: string; label: string; num?: boolean; title?: string } = $props();
</script>

<th class:num aria-sort={sort?.key === key ? (sort.dir === "asc" ? "ascending" : "descending") : "none"}>
  <button type="button" class="sort" data-dir={sort?.key === key ? sort.dir : ""} onclick={() => (sort = nextSort(sort, key))}
    data-tip={title || undefined} aria-label={title || undefined}>{label}</button>
</th>
