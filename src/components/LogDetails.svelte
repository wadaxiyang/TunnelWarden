<script lang="ts">
  import { t } from '../i18n';
  import type { LogEntry } from '../types';
  let { entry }: { entry: LogEntry } = $props();
</script>
{#if entry.source || entry.session_id || Object.keys(entry.fields ?? {}).length}
  <details class="log-details">
    <summary>{$t('Diagnostic details')}</summary>
    <dl>
      {#if entry.source}<dt>{$t('Source')}</dt><dd>{entry.source}</dd>{/if}
      {#if entry.session_id}<dt>{$t('App session')}</dt><dd>{entry.session_id}</dd>{/if}
      {#each Object.entries(entry.fields ?? {}) as [key, value]}<dt>{$t(key)}</dt><dd>{value}</dd>{/each}
    </dl>
  </details>
{/if}
