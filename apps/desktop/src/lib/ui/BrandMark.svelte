<script lang="ts">
  import { auditionSource, type Conversation, type Snapshot, type Transport } from '../studio';

  let { size = 18, agent = false, class: className = '', audition = null, transport,
    listening, thinking = false, pending = false, pulse = null }: {
    size?: number;
    agent?: boolean;
    class?: string;
    audition?: Snapshot['audition'];
    transport?: Transport;
    listening?: Conversation['listening'];
    thinking?: boolean;
    pending?: boolean;
    pulse?: 'ready' | 'accepted' | null;
  } = $props();

  const uid = $props.id();
  const playing = $derived(transport?.playing ? auditionSource(audition) : null);
  // 同一请求可携带两段音频，匿名审查只表示整体电平，不透露原版和候选身份。
  const source = $derived(playing ?? (listening?.length === 1 ? listening[0].source : listening?.length ? 'pair' : null));
  const peak = $derived(playing && transport ? Math.max(transport.peakLeft, transport.peakRight)
    : Math.max(0, ...(listening?.map(item => item.rms) ?? [])));
  const level = $derived(peak > 0 ? Math.max(0, Math.min(1, 1 + 20 * Math.log10(peak) / 54)) : 0);
  const state = $derived(pulse ?? source ?? (thinking ? 'thinking' : pending ? 'pending' : 'idle'));
  // 小尺寸略加宽键缝，避免缩到标题栏后粘连。
  const halfGap = $derived(size <= 22 ? 3 : 2.5);
  const star = 'M73 6C75 17 78 20 89 22C78 24 75 27 73 38C71 27 68 24 57 22C68 20 71 17 73 6Z';
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 96 96"
  fill="none"
  class={`brand-mark ${className}`.trim()}
  data-state={agent ? state : undefined}
  aria-hidden="true"
>
  <defs>
    <linearGradient id="{uid}-base" x1=".15" x2=".72" y1="0" y2="1">
      <stop stop-color="var(--mark-bg-start)" />
      <stop offset="1" stop-color="var(--mark-bg-end)" />
    </linearGradient>
    <clipPath id="{uid}-letter">
      <path clip-rule="evenodd" d={`M25 16H52C68 16 76 23 76 35Q76 43 71 45C76 49 79 55 79 62Q79 80 54 80H25Q18 80 18 73
        V${63 + halfGap}H33V${63 - halfGap}H18V${33 + halfGap}H33V${33 - halfGap}H18V23Q18 16 25 16Z
        M36 27H52A6 6 0 0 1 52 39H36Z M36 57H54A6 6 0 0 1 54 69H36Z`} />
    </clipPath>
    {#if agent}
      <mask id="{uid}-gap" x="0" y="0" width="96" height="96" maskUnits="userSpaceOnUse">
        <rect width="96" height="96" fill="white" />
        <path d={star} fill="black" stroke="black" stroke-width="7" stroke-linejoin="round" />
      </mask>
    {/if}
  </defs>
  <rect width="96" height="96" rx="22" fill="url(#{uid}-base)" />
  <g mask={agent ? `url(#${uid}-gap)` : undefined}>
    <g transform={agent ? 'translate(1.6 11) scale(.84)' : undefined}>
      <g transform="translate(48 48) skewX(-10) translate(-48 -48)">
        <g clip-path="url(#{uid}-letter)">
          <path class="upper" d="M0 0H96V44.5H0Z" fill="var(--mark-upper)" />
          <path class="lower" d="M0 51.5H96V96H0Z" fill="var(--mark-lower)" />
        </g>
      </g>
    </g>
  </g>
  {#if agent}
    {#if state === 'thinking'}
      <rect class="sweep" x="34.5" y="49.6" width="15" height="3.4" rx="1.7" fill="white" />
    {:else if source}
      <rect class="signal" x="18.5" y="49.45" width="47" height="3.7" rx="1.85"
        fill="#73edff" style:transform={`scaleX(${level})`} />
    {/if}
    <path class="spark" d={star} fill="var(--mark-upper)" />
  {/if}
  <rect x=".75" y=".75" width="94.5" height="94.5" rx="21.5" stroke="var(--mark-border)" stroke-width="1.5" />
</svg>

<style>
  .brand-mark {
    display: block;
    flex: 0 0 auto;
    border-radius: 22.9167%;
    box-shadow: var(--mark-shadow);
    transition: box-shadow 160ms var(--ease);
  }
  .spark, .signal { transform-box: fill-box; transform-origin: center; }
  .signal { transition: transform 70ms linear; }
  .upper, .lower { transition: opacity 120ms, filter 120ms; }
  [data-state="original"] .upper, [data-state="candidate"] .lower { filter: brightness(1.3) drop-shadow(0 0 3px #99ebff); }
  [data-state="original"] .lower, [data-state="candidate"] .upper { opacity: .57; }
  [data-state="pending"] .spark { fill: #fff; }
  [data-state="thinking"] .spark { animation: breathe 1.65s ease-in-out infinite; }
  .sweep { animation: pass 1.65s ease-in-out infinite; }
  [data-state="ready"] .spark { animation: bright 520ms ease-out; }
  [data-state="accepted"] .spark { animation: settle 320ms ease-out; }
  @keyframes pass {
    0%,10% { opacity: 0; transform: translateX(-17px); }
    26%,68% { opacity: 1; }
    82%,100% { opacity: 0; transform: translateX(17px); }
  }
  @keyframes breathe { 0%,100% { opacity: .65; transform: scale(.92); } 60% { opacity: 1; transform: scale(1.03); } }
  @keyframes bright { 33% { transform: scale(1.26); fill: #fff; filter: drop-shadow(0 0 3px #adfaff); } 75% { transform: scale(.97); } }
  @keyframes settle { 45% { transform: scale(.66); } }
  :global(:root[data-motion="reduced"]) :is(.signal, .sweep) { display: none; }
  @media (prefers-reduced-motion: reduce) {
    :global(:root:not([data-motion="full"])) :is(.signal, .sweep) { display: none; }
  }
</style>
