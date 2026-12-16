import { useLayoutEffect, useRef, useState } from 'react';

// The app's opening: the day's schedule fills three lanes, the play head runs along them, the
// lanes gather behind it and become the logo, which then takes its place in the top bar.
// Once per start of the app; a click or a key goes straight in.

/** The logo is 40 units wide (see `Logo` in ui.tsx), drawn here at this size. */
const SIZE = 128;
const U = SIZE / 40;
const BAR = { left: 5.2 * U, width: 20.6 * U, height: 3.6 * U };
const LANE = { height: 34, gap: 62 };
/** Parts of the lanes that have something planned, in % of the width. */
const PLAN: [number, number][][] = [
  [[3, 15], [20, 9], [31, 21], [56, 12], [71, 25]],
  [[8, 24], [35, 13], [51, 8], [62, 29]],
  [[2, 10], [15, 18], [36, 10], [49, 24], [77, 18]],
];
const SEEN = 'phang-intro';
const root = document.documentElement;

const still = () => window.matchMedia('(prefers-reduced-motion: reduce)').matches;

function wanted(): boolean {
  try {
    if (sessionStorage.getItem(SEEN)) return false;
    sessionStorage.setItem(SEEN, '1');
  } catch { /* shown again after a reload, no harm */ }
  return !still();
}

export function Intro() {
  const [on, setOn] = useState(wanted);
  const box = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    if (!on) return;
    const el = box.current!;
    const all = (s: string) => [...el.querySelectorAll<HTMLElement>(s)];
    const one = (s: string) => all(s)[0];
    const timers: number[] = [];
    const at = (ms: number, f: () => void) => timers.push(window.setTimeout(f, ms));
    let leaving = false;
    root.dataset.intro = 'on';

    const end = () => { delete root.dataset.intro; setOn(false); };

    const leave = () => {
      if (leaving) return;
      leaving = true;
      root.dataset.intro = 'leaving';
      const opts: KeyframeAnimationOptions = { duration: 560, easing: 'cubic-bezier(0.65, 0, 0.2, 1)', fill: 'forwards' };
      const mark = one('.intro-mark');
      const word = one('.intro-word');
      const to = document.querySelector('.brand svg')?.getBoundingClientRect();
      const text = document.querySelector('.brand span')?.getBoundingClientRect();
      const fly = (from: DOMRect, dest: DOMRect, k: number) => `translate(${dest.left - from.left}px, ${dest.top + dest.height / 2 - (from.top + (from.height * k) / 2)}px) scale(${k})`;
      if (to?.width) mark.animate({ transform: ['none', fly(mark.getBoundingClientRect(), to, to.width / SIZE)] }, opts);
      else mark.animate({ opacity: [1, 0] }, opts);
      const w = word.getBoundingClientRect();
      if (text?.width) word.animate({ transform: ['none', fly(w, text, text.width / w.width)] }, opts);
      else word.animate({ opacity: [1, 0] }, { ...opts, duration: 200 });
      one('.intro-back').animate({ opacity: [1, 0] }, { ...opts, duration: 460 });
      at(opts.duration as number, end);
    };

    const play = () => {
      const r = one('.intro-mark').getBoundingClientRect();
      const W = window.innerWidth;
      const out = 'cubic-bezier(0.16, 1, 0.3, 1)';
      const gather = 'cubic-bezier(0.7, 0, 0.15, 1)';
      el.style.visibility = 'visible';

      all('.intro-lane').forEach((lane, i) => {
        const top = (12 + i * 8) * U - BAR.height / 2;
        const wide = { left: `${-r.left}px`, width: `${W}px`, height: `${LANE.height}px`, top: `${SIZE / 2 + (i - 1) * LANE.gap - LANE.height / 2}px`, borderRadius: '0px' };
        const bar = { left: `${BAR.left}px`, width: `${BAR.width}px`, height: `${BAR.height}px`, top: `${top}px`, borderRadius: `${BAR.height / 2}px` };
        lane.animate([wide, bar], { duration: 520, delay: 900 + i * 45, easing: gather, fill: 'both' });
        lane.animate([{ backgroundColor: '#eeeae3' }, { backgroundColor: '#2e2c28' }], { duration: 240, delay: 1100 + i * 45, fill: 'both' });
        lane.animate({ opacity: [0, 1] }, { duration: 220, fill: 'backwards' });
        [...lane.children].forEach((b, n) => {
          const [x, w] = PLAN[i][n];
          b.animate({ transform: ['scaleX(0)', 'scaleX(1)'] }, { duration: 420, delay: 60 + i * 50 + n * 45, easing: out, fill: 'both' });
          // The play head reaches the middle at 1000 ms: what it has passed lights up.
          const pass = 330 + (Math.min(x + w / 2, 52) / 52) * 560;
          if (x < 50) b.animate([{ backgroundColor: '#d5cfc3' }, { backgroundColor: '#ff7f3a' }], { duration: 160, delay: pass, fill: 'both' });
          b.animate({ opacity: [1, 0] }, { duration: 200, delay: 1080 + i * 45, fill: 'forwards' });
        });
      });

      const head = one('.intro-head');
      const away = -(r.left + SIZE);
      head.animate({ transform: [`translateX(${away}px)`, 'none'] }, { duration: 820, delay: 240, easing: 'cubic-bezier(0.45, 0.05, 0.25, 1)', fill: 'both' });
      one('.intro-line').animate({ transform: ['scaleY(1)', 'scaleY(0)'] }, { duration: 260, delay: 980, easing: gather, fill: 'both' });

      one('.intro-tile').animate([{ transform: 'scale(0.4)', opacity: 0 }, { transform: 'scale(1.06)', opacity: 1, offset: 0.6 }, { transform: 'none', opacity: 1 }], { duration: 420, delay: 1140, easing: 'ease-out', fill: 'both' });
      all('.intro-ring').forEach((ring, i) => ring.animate([{ transform: 'none', opacity: 0.75 }, { transform: 'scale(1.32)', opacity: 0 }], { duration: 900, delay: 1500 + i * 260, easing: out, fill: 'forwards' }));
      one('.intro-word').animate([{ clipPath: 'inset(-30% 100% -30% 0)', opacity: 0 }, { clipPath: 'inset(-30% -5% -30% 0)', opacity: 1 }], { duration: 520, delay: 1380, easing: out, fill: 'both' });
      at(2350, leave);
    };

    // The window may not be on the screen yet.
    let begun = false;
    const begin = () => { if (begun || document.hidden) return; begun = true; requestAnimationFrame(() => requestAnimationFrame(play)); };
    begin();
    document.addEventListener('visibilitychange', begin);
    at(1500, () => { if (!begun) end(); });
    const skip = () => (begun ? leave() : end());
    // Drawn for the window's size at the start.
    const W0 = window.innerWidth;
    const resized = () => { if (begun && Math.abs(window.innerWidth - W0) > 4) skip(); };
    window.addEventListener('pointerdown', skip);
    window.addEventListener('keydown', skip);
    window.addEventListener('resize', resized);
    return () => {
      timers.forEach(clearTimeout);
      document.removeEventListener('visibilitychange', begin);
      window.removeEventListener('pointerdown', skip);
      window.removeEventListener('keydown', skip);
      window.removeEventListener('resize', resized);
      delete root.dataset.intro;
    };
  }, [on]);

  if (!on) return null;
  return (
    <div className="intro" ref={box} aria-hidden>
      <div className="intro-back" />
      <div className="intro-mark">
        <i className="intro-ring" /><i className="intro-ring" />
        <i className="intro-tile" />
        {PLAN.map((lane, i) => <div key={i} className="intro-lane">{lane.map(([x, w]) => <i key={x} style={{ left: `${x}%`, width: `${w}%` }} />)}</div>)}
        <div className="intro-head">
          <i className="intro-line" />
          <svg viewBox="0 0 40 40" width={SIZE} height={SIZE}><path d="m24 12.5 11 7.5-11 7.500z" fill="#2e2c28" /></svg>
        </div>
      </div>
      <div className="intro-word">ผังไลฟ์</div>
    </div>
  );
}
