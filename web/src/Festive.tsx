// The Christmas look: snow and a hillside behind the pages, lights under the top bar, a hat on
// the logo. Decoration only: nothing here can be clicked, and it never lies over a button.

/** Christmas is in December, whatever the switch says. */
export const christmas = (d = new Date()) => d.getMonth() === 11;

/** Always the same snow, spread evenly: n-th of a never-repeating sequence, 0–1. */
const spread = (n: number, k: number) => (n * k) % 1;

const FLAKES = Array.from({ length: 48 }, (_, n) => {
  const near = spread(n + 1, 0.7548777);
  const fall = 46 - near * 26 + spread(n + 1, 0.324718) * 8;
  return {
    star: n % 5 === 0,
    size: (n % 5 === 0 ? 9 : 3) + near * 5,
    at: { left: `${spread(n + 1, 0.6180339) * 100}%`, opacity: 0.4 + near * 0.5, animationDuration: `${fall}s`, animationDelay: `${-fall * spread(n + 1, 0.5698403)}s` },
    sway: { animationDuration: `${5 + spread(n + 1, 0.4142135) * 5}s`, animationDelay: `${-10 * spread(n + 1, 0.2360679)}s` },
  };
});

/** Snow: each flake is moved by the graphics card (transforms only), so it is smooth and cheap. */
function Snow() {
  return (
    <div className="snow">
      {FLAKES.map((f, n) => (
        <span key={n} style={f.at}>
          {f.star
            ? <svg width={f.size} height={f.size} viewBox="0 0 12 12" style={f.sway}><path d="M6 1v10M1.7 3.5l8.6 5M10.3 3.5l-8.6 5" /></svg>
            : <i style={{ ...f.sway, width: f.size, height: f.size }} />}
        </span>
      ))}
    </div>
  );
}

const Pine = ({ x, size, far }: { x: string; size: number; far?: boolean }) => (
  <svg className={`pine ${far ? 'far' : ''}`} style={{ left: x }} width={size * 0.7} height={size} viewBox="0 0 70 100">
    <path className="trunk" d="M31 84h8v16h-8z" />
    <path d="M35 4 52 34H43L59 60H48L66 88H4L22 60H11L27 34H18z" strokeWidth="5" strokeLinejoin="round" />
  </svg>
);

const BULBS: [number, number, string][] = [[35, 30, 'a'], [27, 44, 'b'], [43, 50, 'c'], [30, 62, 'c'], [49, 70, 'a'], [20, 78, 'a'], [36, 79, 'b'], [53, 82, 'b']];

export function Scene() {
  return (
    <div className="scene" aria-hidden>
      <Snow />
      <div className="hills">
        <svg className="hill back" viewBox="0 0 100 20" preserveAspectRatio="none"><path d="M0 12C14 3 28 4 44 11S76 17 100 5V20H0z" /></svg>
        <Pine x="5%" size={62} far /><Pine x="9%" size={84} far /><Pine x="30%" size={54} far /><Pine x="66%" size={58} far /><Pine x="70%" size={76} far />
        <svg className="hill" viewBox="0 0 100 20" preserveAspectRatio="none"><path d="M0 10C18 18 36 17 52 12S84 5 100 12V20H0z" /></svg>
        <Pine x="2%" size={78} /><Pine x="86%" size={70} />
        <svg className="tree" width="98" height="140" viewBox="0 0 70 100">
          <path className="trunk" d="M31 84h8v16h-8z" />
          <path d="M35 14 52 38H43L59 62H48L66 88H4L22 62H11L27 38H18z" strokeWidth="5" strokeLinejoin="round" />
          <path className="star-top" d="m35 1 3 6.6 7.2.8-5.4 4.9 1.5 7.1L35 16.8l-6.3 3.6 1.5-7.1-5.4-4.9 7.2-.8z" />
          {BULBS.map(([x, y, k]) => <circle key={`${x} ${y}`} className={`bulb ${k}`} cx={x} cy={y} r="2.6" />)}
        </svg>
      </div>
    </div>
  );
}

/** A string of lights; scrolls away with the page, so it never covers what is read. */
export const Lights = () => <div className="lights" aria-hidden><i className="wire" /><i className="lit a" /><i className="lit b" /><i className="lit c" /></div>;

export const Hat = () => (
  <svg className="hat" viewBox="0 0 34 26" width="27" height="21" aria-hidden>
    <path d="M5 19C6 9 14 2 22 4c5 1 8 6 8 11-3-3-5-4-7-3 2 2 3 4 3 7z" fill="#c8402f" />
    <rect x="2" y="17.5" width="27" height="7" rx="3.5" fill="#fff" stroke="#d8d3c9" />
    <circle cx="30" cy="16.5" r="3.5" fill="#fff" stroke="#d8d3c9" />
  </svg>
);
