<script module lang="ts">
  export type IconName =
    | 'rewind' | 'play' | 'stop' | 'record' | 'metronome' | 'loop'
    | 'save' | 'export' | 'folder' | 'undo' | 'redo' | 'sidebar' | 'menu'
    | 'chevron-down' | 'chevron-up' | 'close' | 'sliders' | 'plus'
    | 'midi' | 'audio' | 'bus' | 'import' | 'template' | 'mic'
    | 'clip-add' | 'lock' | 'unlock' | 'automation' | 'magnet' | 'scissors'
    | 'pencil' | 'cursor' | 'music-note' | 'octave-down' | 'octave-up' | 'fit'
    | 'eye' | 'chat-dock' | 'instrument' | 'library' | 'plug' | 'snowflake'
    | 'expand' | 'command' | 'follow' | 'team' | 'layers' | 'chords' | 'offbeat' | 'shorter' | 'taller' | 'back' | 'copy' | 'media' | 'organize'
    | 'power' | 'trash' | 'sparkle' | 'minus' | 'check' | 'diff';
</script>

<script lang="ts">
  let { name, size = 14, strokeWidth = 1.4, class: className = '' }: {
    name: IconName;
    size?: number;
    strokeWidth?: number;
    class?: string;
  } = $props();
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 16 16"
  fill="none"
  class={`studio-icon ${className}`.trim()}
  aria-hidden="true"
>
  {#if name === 'expand'}
    <path d="M9 2h5v5M14 2 9 7M7 14H2V9m0 5 5-5" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" stroke-linejoin="round"/>
  {:else if name === 'command'}
    <g stroke="currentColor" stroke-width={strokeWidth} stroke-linejoin="round" stroke-linecap="round">
      <rect x="1.25" y="2.5" width="13.5" height="11" rx="2"/><path d="m4 6 2 2-2 2m4 0h3.5"/>
    </g>
  {:else if name === 'follow'}
    <path d="M2 3h5L4.5 6zM4.5 6v8" stroke="currentColor" stroke-width={strokeWidth} fill="currentColor" stroke-linejoin="round"/>
    <path d="M7 9h7m-3-3 3 3-3 3" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" stroke-linejoin="round"/>
  {:else if name === 'team'}
    <g stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" stroke-linejoin="round">
      <circle cx="6.6" cy="5" r="2.5"/><path d="M1.9 13.2c.1-2.6 1.9-4.1 4.7-4.1s4.6 1.5 4.7 4.1M11 2.9a2.3 2.3 0 0 1 .1 4.4m1.2 2a4.2 4.2 0 0 1 2.1 3.7"/>
    </g>
  {:else if name === 'layers'}
    <path d="M1.5 5 8 1.8 14.5 5 8 8.2zM1.5 8 8 11.2 14.5 8M1.5 11 8 14.2 14.5 11" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width={strokeWidth}/>
  {:else if name === 'chords'}
    <path d="M2 3h9M2 8h12M2 13h7" stroke="currentColor" stroke-linecap="round" stroke-width="2.3"/>
  {:else if name === 'offbeat'}
    <path d="M2 2v12m12-12v12M5 5h6L9 3m2 2L9 7" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width={strokeWidth}/>
    <rect x="7" y="9" width="5" height="3" rx="1" fill="currentColor"/>
  {:else if name === 'shorter' || name === 'taller'}
    <path d={name==='shorter'?'M2 8h12M5 2l3 3 3-3M5 14l3-3 3 3':'M2 8h12M5 5l3-3 3 3M5 11l3 3 3-3'} stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width={strokeWidth}/>
  {:else if name === 'back'}
    <path d="M6 3 2 7l4 4M2 7h8a4 4 0 0 1 4 4v2" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width={strokeWidth}/>
  {:else if name === 'copy'}
    <g stroke="currentColor" stroke-width={strokeWidth}><rect x="5.5" y="5.5" width="8" height="8.5" rx="1.4"/><path d="M3 10H2V3q0-1 1-1h7v1"/></g>
  {:else if name === 'media'}
    <path d="M2 3h12M2 6h12M2 11h2m1-2v4m3-6v8m3-6v4m1-2h2" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round"/>
  {:else if name === 'organize'}
    <path d="M2 3h12M2 6h7M2 9h4m2 1 3 3 3-3m-3-4v7" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" stroke-linejoin="round"/>
  {:else if name === 'rewind'}
    <path d="M3.5 3.5v9" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
    <path d="M12.5 3.8L6.2 8l6.3 4.2V3.8Z" fill="currentColor" />
  {:else if name === 'play'}
    <path d="M4.5 3.2L12.8 8l-8.3 4.8V3.2Z" fill="currentColor" />
  {:else if name === 'stop'}
    <rect x="3.8" y="3.8" width="8.4" height="8.4" rx="1.6" fill="currentColor" />
  {:else if name === 'record'}
    <circle cx="8" cy="8" r="4.3" fill="currentColor" />
  {:else if name === 'metronome'}
    <path d="M4.2 13.5h7.6l-1.9-10.2a.9.9 0 0 0-.88-.74H6.98a.9.9 0 0 0-.88.74L4.2 13.5Z" stroke="currentColor" stroke-width={strokeWidth} stroke-linejoin="round" />
    <path d="M8 11.2 11.4 5.2" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
    <circle cx="10.4" cy="6.9" r="1.15" fill="currentColor" />
  {:else if name === 'loop'}
    <path d="M3 6.2h7.6a2.3 2.3 0 0 1 0 4.6H9.2" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
    <path d="M5.2 4 3 6.2l2.2 2.2" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" stroke-linejoin="round" />
    <path d="M13 9.8H5.4a2.3 2.3 0 0 1 0-4.6h1.4" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
    <path d="M10.8 12 13 9.8l-2.2-2.2" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" stroke-linejoin="round" />
  {:else if name === 'save'}
    <path d="M3 3.2a1.2 1.2 0 0 1 1.2-1.2h6.3l2.5 2.5v8.3a1.2 1.2 0 0 1-1.2 1.2H4.2A1.2 1.2 0 0 1 3 12.8V3.2Z" stroke="currentColor" stroke-width={strokeWidth} stroke-linejoin="round" />
    <path d="M5.5 2v3.5h4.5V2" stroke="currentColor" stroke-width={strokeWidth} stroke-linejoin="round" />
    <rect x="5.2" y="8.8" width="5.6" height="4.2" rx="0.6" stroke="currentColor" stroke-width={strokeWidth} />
  {:else if name === 'export'}
    <path d="M8 2.5v7.5M5.2 5.2 8 2.4l2.8 2.8" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" stroke-linejoin="round" />
    <path d="M2.8 10.2v2.2a1.1 1.1 0 0 0 1.1 1.1h8.2a1.1 1.1 0 0 0 1.1-1.1v-2.2" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
  {:else if name === 'folder'}
    <path d="M2.2 4.4a1.2 1.2 0 0 1 1.2-1.2h3l1.3 1.4h4.9a1.2 1.2 0 0 1 1.2 1.2v6.1a1.2 1.2 0 0 1-1.2 1.2H3.4a1.2 1.2 0 0 1-1.2-1.2V4.4Z" stroke="currentColor" stroke-width={strokeWidth} stroke-linejoin="round" />
  {:else if name === 'undo'}
    <path d="M5 6.2h5.2a3 3 0 1 1 0 6H7.2M5 6.2 7.5 3.7M5 6.2 7.5 8.7" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" stroke-linejoin="round" />
  {:else if name === 'redo'}
    <path d="M11 6.2H5.8a3 3 0 1 0 0 6h3M11 6.2 8.5 3.7M11 6.2 8.5 8.7" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" stroke-linejoin="round" />
  {:else if name === 'sidebar'}
    <rect x="2" y="2.6" width="12" height="10.8" rx="1.8" stroke="currentColor" stroke-width={strokeWidth} />
    <path d="M10 2.8v10.4" stroke="currentColor" stroke-width={strokeWidth} />
  {:else if name === 'menu'}
    <path d="M2.6 4.4h10.8M2.6 8h10.8M2.6 11.6h10.8" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
  {:else if name === 'chevron-down'}
    <path d="M4.2 6.2 8 10l3.8-3.8" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" stroke-linejoin="round" />
  {:else if name === 'chevron-up'}
    <path d="M4.2 9.8 8 6l3.8 3.8" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" stroke-linejoin="round" />
  {:else if name === 'close'}
    <path d="M4.2 4.2 11.8 11.8M11.8 4.2 4.2 11.8" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
  {:else if name === 'sliders'}
    <path d="M3 4.5h10M3 8h10M3 11.5h10" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
    <circle cx="6" cy="4.5" r="1.4" fill="var(--paper)" stroke="currentColor" stroke-width={strokeWidth} />
    <circle cx="10.5" cy="8" r="1.4" fill="var(--paper)" stroke="currentColor" stroke-width={strokeWidth} />
    <circle cx="7.2" cy="11.5" r="1.4" fill="var(--paper)" stroke="currentColor" stroke-width={strokeWidth} />
  {:else if name === 'plus'}
    <path d="M8 3.2v9.6M3.2 8h9.6" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
  {:else if name === 'midi'}
    <rect x="2.2" y="3" width="11.6" height="10" rx="1.6" stroke="currentColor" stroke-width={strokeWidth} />
    <path d="M6.1 3v10M9.9 3v10" stroke="currentColor" stroke-width={1.1} opacity="0.55" />
    <rect x="4.9" y="3" width="2.2" height="5.5" rx="0.5" fill="currentColor" />
    <rect x="8.9" y="3" width="2.2" height="5.5" rx="0.5" fill="currentColor" />
  {:else if name === 'audio'}
    <path d="M2.2 8v0M4.5 5.4v5.2M6.8 3.2v9.6M9.2 4.8v6.4M11.5 2.8v10.4M13.8 6.4v3.2" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
  {:else if name === 'bus'}
    <circle cx="3.6" cy="4.4" r="1.4" stroke="currentColor" stroke-width={strokeWidth} />
    <circle cx="3.6" cy="11.6" r="1.4" stroke="currentColor" stroke-width={strokeWidth} />
    <circle cx="12.4" cy="8" r="1.6" stroke="currentColor" stroke-width={strokeWidth} />
    <path d="M5 4.4h2.2c1 0 1.3.7 1.3 1.8v3.6c0 1.1-.3 1.8-1.3 1.8H5M8.5 8h2.3" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
  {:else if name === 'import'}
    <path d="M8 10.2V2.6M5.4 7.6 8 10.3l2.6-2.7" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" stroke-linejoin="round" />
    <path d="M2.8 10.4v2a1.1 1.1 0 0 0 1.1 1.1h8.2a1.1 1.1 0 0 0 1.1-1.1v-2" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
  {:else if name === 'template'}
    <rect x="2.4" y="2.6" width="4.6" height="4.6" rx="1" stroke="currentColor" stroke-width={strokeWidth} />
    <rect x="9" y="2.6" width="4.6" height="4.6" rx="1" stroke="currentColor" stroke-width={strokeWidth} />
    <rect x="2.4" y="9" width="4.6" height="4.4" rx="1" stroke="currentColor" stroke-width={strokeWidth} />
    <rect x="9" y="9" width="4.6" height="4.4" rx="1" stroke="currentColor" stroke-width={strokeWidth} />
  {:else if name === 'mic'}
    <rect x="5.7" y="2.2" width="4.6" height="7.2" rx="2.3" stroke="currentColor" stroke-width={strokeWidth} />
    <path d="M3.6 7.8a4.4 4.4 0 0 0 8.8 0M8 12.2v1.8M5.8 14h4.4" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
  {:else if name === 'clip-add'}
    <rect x="2.2" y="3.5" width="11.6" height="9" rx="1.6" stroke="currentColor" stroke-width={strokeWidth} />
    <path d="M8 5.8v4.4M5.8 8h4.4" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
  {:else if name === 'lock'}
    <rect x="3.4" y="7.2" width="9.2" height="6.4" rx="1.5" stroke="currentColor" stroke-width={strokeWidth} />
    <path d="M5.4 7.2V5.3a2.6 2.6 0 1 1 5.2 0v1.9" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
  {:else if name === 'unlock'}
    <rect x="3.4" y="7.2" width="9.2" height="6.4" rx="1.5" stroke="currentColor" stroke-width={strokeWidth} />
    <path d="M5.4 7.2V5.3a2.6 2.6 0 0 1 4.9-1.2" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
  {:else if name === 'automation'}
    <path d="M2.4 11.8 6 5.6l3.4 4 4.2-6" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" stroke-linejoin="round" />
    <circle cx="6" cy="5.6" r="1.2" fill="currentColor" />
    <circle cx="9.4" cy="9.6" r="1.2" fill="currentColor" />
  {:else if name === 'magnet'}
    <path d="M4.4 3v5a3.6 3.6 0 0 0 7.2 0V3" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
    <path d="M3.3 5.2h2.2M10.5 5.2h2.2" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
  {:else if name === 'scissors'}
    <circle cx="4.5" cy="4.8" r="1.7" stroke="currentColor" stroke-width={strokeWidth} />
    <circle cx="4.5" cy="11.2" r="1.7" stroke="currentColor" stroke-width={strokeWidth} />
    <path d="M6 5.8 13.2 11.5M6 10.2 13.2 4.5" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
  {:else if name === 'pencil'}
    <path d="M10.8 2.6 13.4 5.2 5.7 12.9l-3.1.6.6-3.1 7.6-7.8Z" stroke="currentColor" stroke-width={strokeWidth} stroke-linejoin="round" />
  {:else if name === 'cursor'}
    <path d="M3.6 2.4 12.2 8.2l-3.7.7-1.6 3.7L3.6 2.4Z" stroke="currentColor" stroke-width={strokeWidth} stroke-linejoin="round" />
  {:else if name === 'music-note'}
    <path d="M6.5 11.6V4.2l6.2-1.4v7.4" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" stroke-linejoin="round" />
    <circle cx="4.8" cy="11.8" r="1.8" stroke="currentColor" stroke-width={strokeWidth} />
    <circle cx="11" cy="10.4" r="1.8" stroke="currentColor" stroke-width={strokeWidth} />
  {:else if name === 'octave-down'}
    <path d="M8 3.2v9.6M4.6 9.4 8 12.8l3.4-3.4" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" stroke-linejoin="round" />
  {:else if name === 'octave-up'}
    <path d="M8 12.8V3.2M4.6 6.6 8 3.2l3.4 3.4" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" stroke-linejoin="round" />
  {:else if name === 'fit'}
    <path d="M2.6 6V3.6a1 1 0 0 1 1-1H6M10 2.6h2.4a1 1 0 0 1 1 1V6M13.4 10v2.4a1 1 0 0 1-1 1H10M6 13.4H3.6a1 1 0 0 1-1-1V10" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" stroke-linejoin="round" />
  {:else if name === 'eye'}
    <path d="M2 8s2.3-4 6-4 6 4 6 4-2.3 4-6 4-6-4-6-4Z" stroke="currentColor" stroke-width={strokeWidth} stroke-linejoin="round" />
    <circle cx="8" cy="8" r="1.8" stroke="currentColor" stroke-width={strokeWidth} />
  {:else if name === 'chat-dock'}
    <path d="M3 3.2h10a1.2 1.2 0 0 1 1.2 1.2v6a1.2 1.2 0 0 1-1.2 1.2H7.2L4.2 13.8v-2.2H3A1.2 1.2 0 0 1 1.8 10.4v-6A1.2 1.2 0 0 1 3 3.2Z" stroke="currentColor" stroke-width={strokeWidth} stroke-linejoin="round" />
    <path d="M5.2 6.6h5.6M5.2 9h3.4" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
  {:else if name === 'instrument'}
    <rect x="2.2" y="3.4" width="11.6" height="9.2" rx="1.6" stroke="currentColor" stroke-width={strokeWidth} />
    <circle cx="5.4" cy="8" r="1.4" stroke="currentColor" stroke-width={strokeWidth} />
    <path d="M8.6 6.2h3M8.6 9.8h3" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
  {:else if name === 'library'}
    <path d="M3 3.2h2.8v9.6H3zM7.2 3.2H10v9.6H7.2zM11.4 3.6l2 .5-1.6 8.7-2-.4z" stroke="currentColor" stroke-width={strokeWidth} stroke-linejoin="round" />
  {:else if name === 'plug'}
    <path d="M6 2.6v3M10 2.6v3M4.2 5.6h7.6v2.2a3.8 3.8 0 0 1-7.6 0V5.6ZM8 11.6v2.2" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" stroke-linejoin="round" />
  {:else if name === 'snowflake'}
    <path d="M8 2.2v11.6M2.8 5.1l10.4 5.8M13.2 5.1 2.8 10.9" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
  {:else if name === 'power'}
    <path d="M8 2.6v4.6M5.1 4.6a4.5 4.5 0 1 0 5.8 0" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
  {:else if name === 'trash'}
    <path d="M3.4 4.6h9.2M6 4.6V3.4a.8.8 0 0 1 .8-.8h2.4a.8.8 0 0 1 .8.8v1.2M4.8 4.6l.6 8.2a1 1 0 0 0 1 .9h3.2a1 1 0 0 0 1-.9l.6-8.2" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" stroke-linejoin="round" />
  {:else if name === 'sparkle'}
    <path d="M8 2.2 9.4 6.6 13.8 8 9.4 9.4 8 13.8 6.6 9.4 2.2 8 6.6 6.6 8 2.2Z" stroke="currentColor" stroke-width={strokeWidth} stroke-linejoin="round" />
  {:else if name === 'minus'}
    <path d="M3.2 8h9.6" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" />
  {:else if name === 'check'}
    <path d="M3.2 8.4 6.4 11.6 12.8 4.6" stroke="currentColor" stroke-width={strokeWidth} stroke-linecap="round" stroke-linejoin="round" />
  {:else if name === 'diff'}
    <rect x="2.2" y="3" width="5" height="10" rx="1.1" stroke="currentColor" stroke-width={strokeWidth} />
    <rect x="8.8" y="3" width="5" height="10" rx="1.1" stroke="currentColor" stroke-width={strokeWidth} />
  {/if}
</svg>

<style>
  .studio-icon {
    display: inline-block;
    flex: 0 0 auto;
    vertical-align: middle;
  }
</style>
