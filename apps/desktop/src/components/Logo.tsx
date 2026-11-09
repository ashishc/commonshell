/**
 * Pathfinder mark: "Pf" on a dark tile in Maratha colours. The P is bhagwa
 * saffron; the f's crossbar is a gold swallowtail pennant, after the Bhagwa
 * Dhwaj. The tile stays dark in both themes.
 */
export function Logo({ size = 20 }: { size?: number }): React.JSX.Element {
  return (
    <svg width={size} height={size} viewBox="0 0 64 64" aria-hidden="true" className="shrink-0">
      <rect width="64" height="64" rx="15" fill="#17110c" />
      <rect x="0.75" y="0.75" width="62.5" height="62.5" rx="14.25" fill="none" stroke="#fff" strokeOpacity="0.08" strokeWidth="1.5" />
      <path
        d="M17 49V15.5h9a9.25 9.25 0 0 1 0 18.5h-9"
        fill="none"
        stroke="#f47b20"
        strokeWidth="7.5"
        strokeLinejoin="round"
        strokeLinecap="round"
      />
      <path d="M46 49V26.5a8.5 8.5 0 0 1 8.5-8.5" fill="none" stroke="#f47b20" strokeWidth="7" strokeLinecap="round" />
      <path d="M42.5 28.5h16l-3.6 3.6 3.6 3.6h-16Z" fill="#f5b83d" stroke="#f5b83d" strokeWidth="1" strokeLinejoin="round" />
    </svg>
  );
}
