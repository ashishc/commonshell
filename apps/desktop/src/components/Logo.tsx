/**
 * Commonshell mark: a shell (the C) with a terminal prompt inside it, on a
 * dark tile. The C is saffron; the prompt and cursor are gold, after the Bhagwa
 * Dhwaj. The tile stays dark in both themes.
 */
export function Logo({ size = 20 }: { size?: number }): React.JSX.Element {
  return (
    <svg width={size} height={size} viewBox="0 0 1024 1024" aria-hidden="true" className="shrink-0">
      <rect x="88" y="88" width="848" height="848" rx="200" fill="#15110c" />
      <rect x="98" y="98" width="828" height="828" rx="190" fill="none" stroke="#2a2420" strokeWidth="20" />
      <path d="M698 314 A280 280 0 1 0 698 710" fill="none" stroke="#f47b20" strokeWidth="112" strokeLinecap="round" />
      <path d="M400 418 L528 512 L400 606" fill="none" stroke="#f5b83d" strokeWidth="62" strokeLinecap="round" strokeLinejoin="round" />
      <rect x="566" y="572" width="122" height="54" rx="10" fill="#f5b83d" />
    </svg>
  );
}
