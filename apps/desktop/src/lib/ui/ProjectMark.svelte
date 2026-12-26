<script lang="ts">
  let { size = 20 }: { size?: number } = $props();
  const uid = $props.id();
</script>

<svg class="project-mark" aria-hidden="true" viewBox="0 0 96 96" width={size} height={size}>
  <path
    fill="var(--doc-bg)"
    stroke="var(--doc-border)"
    stroke-width="2.5"
    stroke-linejoin="round"
    d="M22 4H57L82 29V83Q82 92 73 92H22Q14 92 14 84V12Q14 4 22 4Z"
  />
  <path fill="var(--doc-fold)" d="M56 4V22Q56 30 64 30H82Z" />
  <defs>
    <clipPath id={uid}>
      <path clip-rule="evenodd" d="M25 16H52C68 16 76 23 76 35Q76 43 71 45C76 49 79 55 79 62Q79 80 54 80H25Q18 80 18 73V65.5H33V60.5H18V35.5H33V30.5H18V23Q18 16 25 16Z M36 27H52A6 6 0 0 1 52 39H36Z M36 57H54A6 6 0 0 1 54 69H36Z" />
    </clipPath>
  </defs>
  <g transform="translate(11 19) scale(.77) translate(48 48) skewX(-10) translate(-48 -48)">
    <g clip-path="url(#{uid})">
      <path fill="var(--doc-ink-upper)" d="M0 0H96V44.5H0Z" />
      <path fill="var(--doc-ink-lower)" d="M0 51.5H96V96H0Z" />
    </g>
  </g>
</svg>

<style>
  .project-mark {
    display: block;
    flex: 0 0 auto;
  }
</style>
