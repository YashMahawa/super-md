export default function BrandMark({ className = "" }: { className?: string }) {
  // The Reze linked-notes "R": an ink graph with one red node, inked in the current theme.
  return <svg className={className} xmlns="http://www.w3.org/2000/svg" viewBox="0 0 140 140" role="img" aria-label="Reze logo">
    <rect width="140" height="140" rx="32" fill="var(--surface)" />
    <g transform="translate(2,0)">
      <path d="M40 26 V114 M40 26 L92 46 L40 70 M40 70 L96 114" fill="none" stroke="var(--text)" strokeWidth="5" strokeLinecap="round" strokeLinejoin="round" />
      <g fill="var(--text)"><circle cx="40" cy="26" r="10" /><circle cx="40" cy="70" r="10" /><circle cx="40" cy="114" r="10" /><circle cx="96" cy="114" r="10" /></g>
      <circle cx="92" cy="46" r="13" fill="#D2402A" />
    </g>
  </svg>;
}
