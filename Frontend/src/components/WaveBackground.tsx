/** The pale blue canvas with blue waves and a thin red line, as in every design. */
export function WaveBackground() {
  return (
    <div aria-hidden className="pointer-events-none fixed inset-0 -z-10 overflow-hidden">
      <div className="absolute inset-0 bg-[radial-gradient(120%_80%_at_50%_0%,#f5f9ff_0%,#e4eefd_55%,#d5e5fb_100%)]" />
      <svg
        className="absolute inset-0 h-full w-full"
        viewBox="0 0 1600 1000"
        preserveAspectRatio="none"
      >
        <defs>
          <linearGradient id="wave-bl" x1="0" y1="0" x2="1" y2="1">
            <stop offset="0" stopColor="#bcd3fb" stopOpacity="0.45" />
            <stop offset="1" stopColor="#4f86ee" stopOpacity="0.6" />
          </linearGradient>
          <linearGradient id="wave-tr" x1="1" y1="0" x2="0" y2="1">
            <stop offset="0" stopColor="#4f86ee" stopOpacity="0.55" />
            <stop offset="1" stopColor="#bcd3fb" stopOpacity="0.08" />
          </linearGradient>
          <linearGradient id="sheen" x1="0" y1="0" x2="1" y2="0">
            <stop offset="0" stopColor="#fff" stopOpacity="0" />
            <stop offset="0.5" stopColor="#fff" stopOpacity="0.55" />
            <stop offset="1" stopColor="#fff" stopOpacity="0" />
          </linearGradient>
        </defs>
        <path d="M0 640 C 240 680 420 800 560 1000 L 0 1000 Z" fill="url(#wave-bl)" />
        <path d="M0 760 C 200 800 340 880 420 1000 L 0 1000 Z" fill="#1d5ee6" opacity="0.18" />
        <path
          d="M0 770 C 220 800 400 900 500 1000"
          fill="none"
          stroke="#e53935"
          strokeWidth="2.5"
        />
        <path
          d="M1600 60 C 1460 250 1330 420 1120 560 C 1350 500 1500 420 1600 360 Z"
          fill="url(#wave-tr)"
        />
        <path
          d="M1600 90 C 1490 270 1400 380 1260 480"
          fill="none"
          stroke="#e53935"
          strokeWidth="2.5"
        />
        <path
          d="M-50 560 C 400 420 900 520 1650 260"
          fill="none"
          stroke="url(#sheen)"
          strokeWidth="60"
          opacity="0.6"
        />
      </svg>
    </div>
  );
}
