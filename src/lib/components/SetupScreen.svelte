<script lang="ts">
  import { tr } from "../i18n/index.js";
</script>

<div class="setup">
  <svg class="setup-icon" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="var(--t4)" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">
    <path d="M12 2L2 7l10 5 10-5-10-5z"></path>
    <path d="M2 17l10 5 10-5"></path>
    <path d="M2 12l10 5 10-5"></path>
  </svg>
  <div class="setup-title">{$tr.setup.title}</div>
  <div class="setup-text">{$tr.setup.text}</div>
</div>

<style>
  .setup {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    padding: 48px 24px;
    text-align: center;
  }
  .setup-icon {
    margin-bottom: 8px;
    opacity: 0.5;
  }
  .setup-title {
    font: 600 var(--fs-value)/1 var(--font-ui);
    color: var(--t1);
    margin-bottom: 8px;
  }
  .setup-text {
    font: 400 var(--fs-body)/1.4 var(--font-ui);
    color: var(--t3);
    max-width: 240px;
  }
</style>
