const Svg = ({ size = 16, children, class: className = "" }) => (
  <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" class={`icon ${className}`} aria-hidden="true">
    {children}
  </svg>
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
