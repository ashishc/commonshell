/**
 * Hindwise mark: an H on a dark tile in Maratha colours. The H is bhagwa
 * saffron; its crossbar ends in a gold swallowtail pennant, after the Bhagwa
 * Dhwaj. The tile stays dark in both themes.
 */
export function Logo({ size = 20 }: { size?: number }): React.JSX.Element {
  return (
    <svg width={size} height={size} viewBox="0 0 1024 1024" aria-hidden="true" className="shrink-0">
      <rect x="88" y="88" width="848" height="848" rx="180" fill="#15110c" />
      <rect x="98" y="98" width="828" height="828" rx="170" fill="none" stroke="#2a2420" strokeWidth="20" />
      <rect x="265" y="245" width="97" height="540" rx="48.5" fill="#f47b20" />
      <rect x="652" y="245" width="97" height="540" rx="48.5" fill="#f47b20" />
      <rect x="265" y="462" width="484" height="98" fill="#f47b20" />
      <path d="M645 459H870L825 513L870 567H645Z" fill="#f5b83d" stroke="#f5b83d" strokeWidth="6" strokeLinejoin="round" />
    </svg>
  );
}
