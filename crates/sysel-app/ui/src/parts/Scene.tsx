// The sysel and its burrow. What it does shows the state of the app, and the grain in
// its burrow is the backups that there are.

import type { Status } from '../api.ts';

/** More would not fit into the burrow. */
const MOST_GRAINS = 30;

/** The places of the grains, in rows that get shorter towards the top. */
const PLACES = [9, 8, 6, 4, 3].flatMap((length, row) =>
  Array.from({ length }, (_, index) => ({
    x: 318 + (index - (length - 1) / 2) * 11,
    y: 207 - row * 8,
    turn: (index * 37 + row * 23) % 50,
  })),
);

export function Scene({ mood, copies }: { mood: Status['mood']; copies: number }) {
  return (
    <svg className="scene" viewBox="0 0 420 240" preserveAspectRatio="xMaxYMax meet" aria-hidden="true">
      {mood === 'asleep' ? <Night /> : <circle className="sun" cx="352" cy="52" r="22" />}
      <path
        className="hill"
        d="M0 240C70 238 110 205 160 172 205 142 250 134 300 134 350 134 385 140 420 132V240Z"
      />
      <path className="grass" d="M176 161l-4-13M180 159l1-14M186 156l6-12M352 136l-4-12M357 136l1-14M362 137l6-11" />
      <path className="soil" d="M196 150C206 176 196 186 212 200 232 219 352 222 372 204 392 184 366 158 322 156 282 154 262 176 244 172 230 168 232 152 228 141Z" />
      {PLACES.slice(0, Math.min(copies, MOST_GRAINS)).map(({ x, y, turn }) => (
        <ellipse
          key={`${x} ${y}`}
          className="seed"
          cx={x}
          cy={y}
          rx="5.4"
          ry="3.6"
          transform={`rotate(${turn - 25} ${x} ${y})`}
        />
      ))}
      {mood === 'asleep' ? <Sleeping /> : <Standing mood={mood} />}
    </svg>
  );
}

function Night() {
  return (
    <>
      <path className="moon" d="M352 26a24 24 0 1 0 20 36 20 20 0 0 1-20-36Z" />
      <path className="stars" d="M232 38h.01M276 76h.01M300 30h.01M200 84h.01M396 92h.01M256 104h.01" />
    </>
  );
}

/** Curled up in the burrow. */
function Sleeping() {
  return (
    <g className="sleeping">
      <path className="fur-dark" d="M262 205c-6 8-34 8-44 0 8-8 30-10 44-4Z" />
      <ellipse className="fur" cx="246" cy="196" rx="25" ry="15" />
      <g transform="translate(205 168) rotate(-8 20 20) scale(.34)">
        <Head eyes="closed" full />
      </g>
    </g>
  );
}

/** Upright next to its hole, the way they stand guard. */
function Standing({ mood }: { mood: Status['mood'] }) {
  return (
    <g transform="translate(244 30) scale(.56)">
      <path className="fur-dark" d="M92 180c26 6 44-4 46-26 10 30-14 48-46 42Z" />
      <path className="fur" d="M38 92C24 122 22 168 34 192h60c12-24 10-70-4-100Z" />
      <ellipse className="cream" cx="64" cy="146" rx="21" ry="38" />
      <ellipse className="fur-dark" cx="46" cy="192" rx="17" ry="6" />
      <ellipse className="fur-dark" cx="82" cy="192" rx="17" ry="6" />
      <path className="arms" d="M36 122c4 12 12 16 20 14M92 122c-4 12-12 16-20 14" />
      {mood === 'working' && <ellipse className="seed" cx="64" cy="135" rx="11" ry="7.5" />}
      <g className={mood === 'working' ? 'chewing' : undefined}>
        <Head eyes={mood === 'problem' ? 'wide' : 'open'} full={mood === 'working'} />
      </g>
    </g>
  );
}

/** The head of the icon, see `app.svg`. The cheeks are full only while it carries. */
function Head({ eyes, full }: { eyes: 'open' | 'closed' | 'wide'; full: boolean }) {
  return (
    <>
      <ellipse className="fur-dark" cx="38" cy="33" rx="9.5" ry="10.5" />
      <ellipse className="fur-dark" cx="90" cy="33" rx="9.5" ry="10.5" />
      <path
        className="fur"
        d={
          full
            ? 'M64 16C45 16 33 27 31 44 29 54 11 60 11 83 11 105 32 114 64 114 96 114 117 105 117 83 117 60 99 54 97 44 95 27 83 16 64 16Z'
            : 'M64 16C45 16 33 27 31 44 30 56 24 64 24 80 24 102 42 112 64 112 86 112 104 102 104 80 104 64 98 56 97 44 95 27 83 16 64 16Z'
        }
      />
      <path
        className="fur-dark"
        d="M64 16C56 16 48 18.5 42.5 23 50 27 56 40 64 40 72 40 78 27 85.5 23 80 18.5 72 16 64 16Z"
      />
      <ellipse className="cream" cx={full ? 34 : 44} cy="85" rx={full ? 21 : 15} ry={full ? 21.5 : 18} />
      <ellipse className="cream" cx={full ? 94 : 84} cy="85" rx={full ? 21 : 15} ry={full ? 21.5 : 18} />
      <ellipse className="cream" cx="64" cy="82" rx="18" ry="20" />
      {eyes === 'closed' ? (
        <path className="line" d="M36 52q9 8 18 0M74 52q9 8 18 0" />
      ) : (
        [45, 83].map((x) => (
          <g key={x}>
            <circle className="cream" cx={x} cy="52" r={eyes === 'wide' ? 13.5 : 11.5} />
            <circle className="eye" cx={x} cy="52.5" r={eyes === 'wide' ? 7 : 8.5} />
            <circle className="glint" cx={x + 3} cy="49" r="3" />
          </g>
        ))
      )}
      <path className="nose" d="M57 67q7-4 14 0q-1.5 7.5-7 8.5q-5.5-1-7-8.5Z" />
      {eyes === 'wide' ? (
        <ellipse className="nose" cx="64" cy="89" rx="5" ry="6" />
      ) : (
        <path className="line" d="M64 75v6M54 82q5 4 10-1q5 5 10 1" />
      )}
    </>
  );
}
