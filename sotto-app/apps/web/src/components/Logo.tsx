/**
 * "The Quiet Caret": three waveform bars tapering into a text caret -
 * a voice becoming text at the cursor. Same geometry as assets/brand/mark.svg.
 */
export function LogoMark({ size = 32, title = "Sotto" }: { size?: number; title?: string }) {
  return (
    <svg width={size} height={size} viewBox="0 0 1024 1024" role="img" aria-label={title}>
      <rect x="64" y="64" width="896" height="896" rx="216" fill="#16181F" />
      <rect x="279" y="392" width="72" height="240" rx="36" fill="#F07A42" />
      <rect x="399" y="432" width="72" height="160" rx="36" fill="#F07A42" opacity="0.85" />
      <rect x="519" y="472" width="72" height="80" rx="36" fill="#F07A42" opacity="0.7" />
      <rect x="681" y="272" width="64" height="480" rx="32" fill="#F7F4EE" />
    </svg>
  );
}
