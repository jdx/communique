const Svg = ({ size = 16, children, class: className = "" }) => (
  <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" class={`icon ${className}`} aria-hidden="true">
    {children}
  </svg>
);

export const ShieldKeyIcon = ({ size = 18 }) => (
  <Svg size={size}>
    <path d="M8 1.5L2.5 3.8v4.1c0 3.3 2.3 5.5 5.5 6.6 3.2-1.1 5.5-3.3 5.5-6.6V3.8L8 1.5z" />
    <circle cx="8" cy="7.2" r="1.4" />
    <path d="M8 8.6v2.3" />
  </Svg>
);

export const CheckCircleIcon = ({ size = 15 }) => (
  <Svg size={size}>
    <circle cx="8" cy="8" r="6.25" />
    <path d="M5.4 8.2l1.8 1.8 3.6-3.8" />
  </Svg>
);

export const AlertTriangleIcon = ({ size = 15 }) => (
  <Svg size={size}>
    <path d="M7.1 2.4L1.6 12.2a1 1 0 00.9 1.5h11a1 1 0 00.9-1.5L8.9 2.4a1 1 0 00-1.8 0z" />
    <path d="M8 6.2v3.1" />
    <circle cx="8" cy="11.4" r=".4" fill="currentColor" />
  </Svg>
);

export const XCircleIcon = ({ size = 15 }) => (
  <Svg size={size}>
    <circle cx="8" cy="8" r="6.25" />
    <path d="M5.8 5.8l4.4 4.4M10.2 5.8l-4.4 4.4" />
  </Svg>
);

export const RefreshIcon = ({ size = 15, spin = false }) => (
  <Svg size={size} class={spin ? "spin" : ""}>
    <path d="M13.5 8a5.5 5.5 0 11-1.4-3.7" />
    <path d="M13.5 2.5v2.8h-2.8" />
  </Svg>
);

export const ExternalLinkIcon = ({ size = 13 }) => (
  <Svg size={size}>
    <path d="M9.5 2.5h4v4" />
    <path d="M6.5 9.5l7-7" />
    <path d="M12.5 9.5v3a1 1 0 01-1 1h-8a1 1 0 01-1-1v-8a1 1 0 011-1h3" />
  </Svg>
);

export const CopyIcon = ({ size = 13 }) => (
  <Svg size={size}>
    <rect x="5.5" y="5.5" width="8" height="8" rx="1.5" />
    <path d="M10.5 5.5V3.5a1 1 0 00-1-1h-6a1 1 0 00-1 1v6a1 1 0 001 1h2" />
  </Svg>
);

export const CheckIcon = ({ size = 13 }) => (
  <Svg size={size}>
    <path d="M3 8.5l3.2 3.2L13 4.5" />
  </Svg>
);

export const ChevronIcon = ({ size = 14, open = false }) => (
  <Svg size={size} class={open ? "chev open" : "chev"}>
    <path d="M6 3.5L10.5 8 6 12.5" />
  </Svg>
);

export const SearchIcon = ({ size = 15 }) => (
  <Svg size={size}>
    <circle cx="7.2" cy="7.2" r="4.8" />
    <path d="M11 11l2.8 2.8" />
  </Svg>
);

export const ArrowLeftIcon = ({ size = 15 }) => (
  <Svg size={size}>
    <path d="M13 8H3.5" />
    <path d="M7.5 4L3.5 8l4 4" />
  </Svg>
);

export const SunIcon = ({ size = 15 }) => (
  <Svg size={size}>
    <circle cx="8" cy="8" r="3" />
    <path d="M8 1.5v1.6M8 12.9v1.6M1.5 8h1.6M12.9 8h1.6M3.4 3.4l1.1 1.1M11.5 11.5l1.1 1.1M12.6 3.4l-1.1 1.1M4.5 11.5l-1.1 1.1" />
  </Svg>
);

export const MoonIcon = ({ size = 15 }) => (
  <Svg size={size}>
    <path d="M13.2 9.8A5.5 5.5 0 016.2 2.8a5.5 5.5 0 107 7z" />
  </Svg>
);

export const DiffIcon = ({ size = 14 }) => (
  <Svg size={size}>
    <rect x="2.5" y="2" width="11" height="12" rx="1.5" />
    <path d="M6 6h4M8 4v4M6 11h4" />
  </Svg>
);

export const PackageIcon = ({ size = 14 }) => (
  <Svg size={size}>
    <path d="M8 1.8l5.5 3v6.4L8 14.2l-5.5-3V4.8L8 1.8z" />
    <path d="M2.5 4.8L8 7.8l5.5-3M8 7.8v6.4" />
  </Svg>
);

export const PullRequestIcon = ({ size = 14 }) => (
  <Svg size={size}>
    <circle cx="4.5" cy="4" r="1.7" />
    <circle cx="4.5" cy="12" r="1.7" />
    <circle cx="11.5" cy="12" r="1.7" />
    <path d="M4.5 5.7v4.6M11.5 10.3V6a2 2 0 00-2-2H8" />
    <path d="M9.5 2.5L8 4l1.5 1.5" />
  </Svg>
);

export const ShieldCheckIcon = ({ size = 14 }) => (
  <Svg size={size}>
    <path d="M8 1.6L2.8 3.7v3.9c0 3.1 2.1 5.2 5.2 6.3 3.1-1.1 5.2-3.2 5.2-6.3V3.7L8 1.6z" />
    <path d="M5.7 8.1l1.5 1.5 3.1-3.2" />
  </Svg>
);

export const NoteIcon = ({ size = 14 }) => (
  <Svg size={size}>
    <rect x="2.5" y="2" width="11" height="12" rx="1.5" />
    <path d="M5 5.5h6M5 8.2h6M5 10.8h3.5" />
  </Svg>
);
