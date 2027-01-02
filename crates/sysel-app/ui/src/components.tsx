// The shared parts of all pages. Pages contain no styling of their own.

import {
  type ButtonHTMLAttributes,
  Fragment,
  type InputHTMLAttributes,
  type ReactNode,
  useEffect,
  useId,
  useRef,
  useState,
} from 'react';

// Inside the code it would be a `data:` address, which the window does not allow.
import icon from '../../icons/app.svg?no-inline';
import {
  type Note,
  type Retention,
  type Schedule,
  type Sizes,
  type Step,
  api,
} from './api.ts';
import { count, size, step as stepText } from './format.ts';
import { useAction } from './hooks.ts';
import { Icon, type IconName } from './parts/Icons.tsx';

export function Logo() {
  return <img src={icon} width="32" height="32" alt="" />;
}

export function Page(props: {
  title: string;
  intro?: ReactNode;
  actions?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <>
      <div className="row apart top">
        <div className="grow">
          <h1 className="path">{props.title}</h1>
          {props.intro && <p className="intro">{props.intro}</p>}
        </div>
        {props.actions && <div className="row">{props.actions}</div>}
      </div>
      {props.children}
    </>
  );
}

export function Section(props: { title: string; actions?: ReactNode; children: ReactNode }) {
  const id = useId();
  return (
    <section className="stack" aria-labelledby={id}>
      <div className="row apart">
        <h2 id={id}>{props.title}</h2>
        {props.actions}
      </div>
      {props.children}
    </section>
  );
}

export function Button({
  primary,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & { primary?: boolean }) {
  return <button type="button" className={primary ? 'button primary' : 'button'} {...rest} />;
}

export function LinkButton(props: ButtonHTMLAttributes<HTMLButtonElement>) {
  return <button type="button" className="link" {...props} />;
}

/** An error. Screen readers announce it. */
export function Problem({ text }: { text: string | undefined }) {
  return text ? (
    <div className="warning" role="alert">
      <Icon name="alert" />
      <div className="path">{text}</div>
    </div>
  ) : null;
}

/** Something to be careful about, which is not an error. */
export function Warning({ children }: { children: ReactNode }) {
  return (
    <div className="warning">
      <Icon name="alert" />
      <div>{children}</div>
    </div>
  );
}

/** Words with a picture in front that makes them quicker to find. */
export function Labelled(props: {
  icon: IconName;
  tone?: 'good' | 'bad' | 'muted';
  children: ReactNode;
}) {
  return (
    <div className={props.tone ? `labelled ${props.tone}` : 'labelled'}>
      <Icon name={props.icon} />
      <span className="path">{props.children}</span>
    </div>
  );
}

/** Names and what belongs to them. Those without a value are left out. */
export function Facts({ facts }: { facts: Record<string, ReactNode> }) {
  return (
    <dl className="facts">
      {Object.entries(facts).map(
        ([name, value]) =>
          value && (
            <Fragment key={name}>
              <dt>{name}</dt>
              <dd>{value}</dd>
            </Fragment>
          ),
      )}
    </dl>
  );
}

/** Links between the parts of a page. */
export function Tabs(props: {
  label: string;
  tabs: { href: string; title: string }[];
  current: string;
}) {
  return (
    <nav className="tabs" aria-label={props.label}>
      {props.tabs.map(({ href, title }) => (
        <a key={href} href={href} aria-current={href === props.current ? 'page' : undefined}>
          {title}
        </a>
      ))}
    </nav>
  );
}

/** A line of a list that opens to show more. */
export function Entry(props: {
  icon: IconName;
  tone?: 'good' | 'bad' | 'muted';
  title: string;
  text: ReactNode;
  end?: ReactNode;
  open: boolean;
  onToggle: () => void;
  children: ReactNode;
}) {
  return (
    <div>
      <button type="button" className="entry" aria-expanded={props.open} onClick={props.onToggle}>
        <span className={props.tone}>
          <Icon name={props.icon} />
        </span>
        <span className="strong">{props.title}</span>
        <span className="path">{props.text}</span>
        <span className="muted number">{props.end}</span>
        <Icon name="more" />
      </button>
      {props.open && <div className="opened stack">{props.children}</div>}
    </div>
  );
}

/** Where one is in a guide. */
export function Steps({ steps, current }: { steps: string[]; current: number }) {
  return (
    <ol className="progress" aria-label="Steps">
      {steps.map((step, index) => (
        <li
          key={step}
          className={index < current ? 'done' : undefined}
          aria-current={index === current ? 'step' : undefined}
        >
          {step}
        </li>
      ))}
    </ol>
  );
}

export function Field(props: {
  label: string;
  hint?: ReactNode;
  short?: boolean;
  children: ReactNode;
}) {
  return (
    <label className={props.short ? 'field short' : 'field'}>
      <span>{props.label}</span>
      {props.children}
      {props.hint && <span className="muted">{props.hint}</span>}
    </label>
  );
}

export function Check(props: {
  label: string;
  hint?: ReactNode;
  checked: boolean;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <label className="choice">
      <input
        type="checkbox"
        checked={props.checked}
        disabled={props.disabled}
        onChange={(event) => props.onChange(event.target.checked)}
      />
      <span>
        <span>{props.label}</span>
        {props.hint && <span className="muted"> {props.hint}</span>}
      </span>
    </label>
  );
}

/** A setting that is on or off and saved at once. */
export function Switch(props: {
  label: string;
  hint?: ReactNode;
  checked: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <label className="setting">
      <span>
        {props.label}
        {props.hint && (
          <>
            <br />
            <span className="muted">{props.hint}</span>
          </>
        )}
      </span>
      <input
        type="checkbox"
        role="switch"
        className="switch"
        checked={props.checked}
        onChange={(event) => props.onChange(event.target.checked)}
      />
    </label>
  );
}

/** Whether a backup is encrypted. The same question wherever one is made or changed. */
export function EncryptCheck(props: { checked: boolean; onChange: (encrypt: boolean) => void }) {
  return (
    <div className="panel stack">
      <Switch
        label="Encrypt this backup"
        hint="Only your password opens it. Recommended."
        checked={props.checked}
        onChange={props.onChange}
      />
      {!props.checked && (
        <Warning>
          Without encryption, anyone who gets the files can read them, with every password and key
          that is inside.
        </Warning>
      )}
    </div>
  );
}

/** Says who can read a backup. */
export function Encryption({ encrypted }: { encrypted: boolean }) {
  return (
    <span className={encrypted ? 'tag' : 'tag bad'}>
      <Icon name={encrypted ? 'lock' : 'unlocked'} />
      {encrypted ? 'Encrypted' : 'Not encrypted'}
    </span>
  );
}

/** One of several choices, each with an explanation. */
export function Choice(props: {
  name: string;
  icon?: IconName;
  label: string;
  hint: string;
  checked: boolean;
  disabled?: boolean;
  onChoose: () => void;
}) {
  return (
    <label className="choice panel">
      <input
        type="radio"
        name={props.name}
        checked={props.checked}
        disabled={props.disabled}
        onChange={() => props.onChoose()}
      />
      {props.icon && <Icon name={props.icon} />}
      <span>
        <span className="strong">{props.label}</span>
        <br />
        <span className="muted">{props.hint}</span>
      </span>
    </label>
  );
}

/**
 * A text box that reports its value only when the user is done with it. While
 * someone types 12, a backup must not see that only 1 copy should be kept.
 */
export function SlowInput({
  value,
  onDone,
  ...rest
}: { value: string; onDone: (value: string) => void } & Omit<
  InputHTMLAttributes<HTMLInputElement>,
  'value' | 'onChange' | 'onBlur'
>) {
  const [text, setText] = useState(value);
  useEffect(() => setText(value), [value]);
  const done = (input: HTMLInputElement) => {
    if (text === value) return;
    if (input.validity.valid && text !== '') onDone(text);
    else setText(value);
  };
  return (
    <input
      {...rest}
      value={text}
      onChange={(event) => setText(event.target.value)}
      onBlur={(event) => done(event.target)}
      onKeyDown={(event) => event.key === 'Enter' && done(event.currentTarget)}
    />
  );
}

/** A folder on this PC, typed or chosen. */
export function FolderField(props: {
  label: string;
  value: string;
  placeholder: string;
  hint?: ReactNode;
  onChange: (folder: string) => void;
}) {
  const { error, run } = useAction();
  const choose = () =>
    run(async () => {
      const folder = await api.pickFolder(props.label);
      if (folder !== null) props.onChange(folder);
    });
  return (
    <div className="stack">
      <div className="row bottom">
        <div className="grow">
          <Field label={props.label}>
            <input
              type="text"
              value={props.value}
              placeholder={props.placeholder}
              spellCheck={false}
              onChange={(event) => props.onChange(event.target.value)}
            />
          </Field>
        </div>
        <Button onClick={choose}>Choose folder</Button>
      </div>
      {props.hint && <p className="muted">{props.hint}</p>}
      <Problem text={error} />
    </div>
  );
}

/** Paths to leave out, as text. See `lines`. */
export function ExcludeField(props: { value: string; onChange: (text: string) => void }) {
  return (
    <Field
      label="Leave out (optional)"
      hint="One path per line, inside the folder. Good for what you could download again."
    >
      <textarea
        value={props.value}
        placeholder={'cache/images\nold'}
        spellCheck={false}
        onChange={(event) => props.onChange(event.target.value)}
      />
    </Field>
  );
}

export function ScheduleFields(props: {
  value: Schedule;
  onChange: (schedule: Schedule) => void;
}) {
  const { value, onChange } = props;
  const usual = [1, 2, 3, 7, 14, 30];
  const choices = usual.includes(value.every_days) ? usual : [value.every_days, ...usual];
  const names: Record<number, string> = { 1: 'Every day', 7: 'Once a week' };
  return (
    <>
      <div className="row">
        <div className="grow">
          <Field label="How often">
            <select
              value={value.every_days}
              onChange={(event) => onChange({ ...value, every_days: Number(event.target.value) })}
            >
              {choices.map((days) => (
                <option key={days} value={days}>
                  {names[days] ?? `Every ${days} days`}
                </option>
              ))}
            </select>
          </Field>
        </div>
        <Field label="Time" short>
          <SlowInput
            type="time"
            value={value.time.slice(0, 5)}
            onDone={(time) => onChange({ ...value, time: `${time}:00` })}
          />
        </Field>
      </div>
      <Switch
        label="Catch up if the PC was off or asleep at that time"
        checked={value.catch_up}
        onChange={(catch_up) => onChange({ ...value, catch_up })}
      />
    </>
  );
}

export function RetentionFields(props: {
  value: Retention;
  onChange: (retention: Retention) => void;
}) {
  const { value, onChange } = props;
  const field = (name: keyof Retention, label: string) => (
    <Field label={label} short>
      <SlowInput
        type="number"
        min={0}
        max={999}
        step={1}
        value={String(value[name])}
        onDone={(number) => onChange({ ...value, [name]: Number(number) })}
      />
    </Field>
  );
  return (
    <>
      <div className="row">
        {field('daily', 'Days')}
        {field('weekly', 'Weeks')}
        {field('monthly', 'Months')}
      </div>
      <p className="muted">
        Sysel keeps one copy for each of them and deletes older ones, but only after a new backup
        has been saved and checked. The newest copy and those that you keep forever always stay.
      </p>
    </>
  );
}

/** A bar that fills up, or moves if nobody knows how much is left. */
export function Bar({ percent }: { percent: number | null }) {
  return (
    <div
      className="bar"
      role="progressbar"
      aria-label="Progress"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={percent ?? undefined}
    >
      {percent === null ? (
        <div className="unknown" />
      ) : (
        <div style={{ width: `${percent}%` }} />
      )}
    </div>
  );
}

/** A task that the user is waiting for, with a way out. */
export function TaskProgress({ step }: { step: Step }) {
  const percent =
    'total' in step && step.total > 0
      ? Math.min(100, Math.floor((step.bytes * 100) / step.total))
      : null;
  return (
    <div className="stack">
      <div className="row apart">
        <span className="path">{stepText(step)}</span>
        <Button onClick={() => void api.stopTask()}>Stop</Button>
      </div>
      <Bar percent={percent} />
    </div>
  );
}

/** Asks for something in a window of its own. It stays open while it is busy. */
export function FormDialog(props: {
  title: string;
  busy: boolean;
  error: string | undefined;
  onStart: () => void;
  onClose: () => void;
  children: (close: () => void) => ReactNode;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => dialog.current?.showModal(), []);
  return (
    <dialog
      ref={dialog}
      aria-label={props.title}
      onClose={props.onClose}
      // Escape would hide a task that goes on. The browser lets a page refuse the
      // `cancel` event only once, so the key has to be stopped as well.
      onKeyDown={(event) => props.busy && event.key === 'Escape' && event.preventDefault()}
      onCancel={(event) => props.busy && event.preventDefault()}
    >
      <form
        className="stack wide"
        onSubmit={(event) => {
          event.preventDefault();
          props.onStart();
        }}
      >
        <h2 className="path">{props.title}</h2>
        {props.children(() => dialog.current?.close())}
        <Problem text={props.error} />
      </form>
    </dialog>
  );
}

/** Files with a remark for each. `total` may be larger than the list. */
export function Notes(props: { title: string; notes: Note[]; total?: number }) {
  const total = props.total ?? props.notes.length;
  if (total === 0) return null;
  const hidden = total - props.notes.length;
  return (
    <div>
      <p className="strong">{props.title}</p>
      <ul className="notes" tabIndex={0} aria-label={props.title}>
        {props.notes.map((note) => (
          <li key={note.path}>
            {note.path} <span className="muted">{note.reason}</span>
          </li>
        ))}
        {hidden > 0 && <li className="muted">and {count(hidden, 'more', 'more')}</li>}
      </ul>
    </div>
  );
}

/** Folders with their sizes. With `onExclude`, each can be left out. */
export function SizeTable(props: {
  sizes: Sizes;
  excluded?: string[];
  onExclude?: (excluded: string[]) => void;
}) {
  const { sizes, excluded = [], onExclude } = props;
  const loose = {
    bytes: sizes.bytes - sum(sizes.folders, 'bytes'),
    files: sizes.files - sum(sizes.folders, 'files'),
  };
  const folders = sizes.folders.toSorted((a, b) => b.bytes - a.bytes);
  const left = folders.filter((folder) => excluded.includes(folder.name));
  const include = (name: string, included: boolean) =>
    onExclude?.(included ? excluded.filter((other) => other !== name) : [...excluded, name]);
  return (
    <div>
      <table>
        <thead>
          <tr>
            <th>Folder</th>
            <th className="number">Files</th>
            <th className="number">Size</th>
          </tr>
        </thead>
        <tbody>
          {folders.map(({ name, files, bytes }) => (
            <tr key={name} className={excluded.includes(name) ? 'muted' : undefined}>
              <td>
                {onExclude ? (
                  <Check
                    label={name}
                    checked={!excluded.includes(name)}
                    onChange={(included) => include(name, included)}
                  />
                ) : (
                  name
                )}
              </td>
              <td className="number">{files.toLocaleString('en')}</td>
              <td className="number">{size(bytes)}</td>
            </tr>
          ))}
          {loose.files > 0 && (
            <tr>
              <td className="muted">Files next to the folders</td>
              <td className="number">{loose.files.toLocaleString('en')}</td>
              <td className="number">{size(loose.bytes)}</td>
            </tr>
          )}
          <tr className="strong">
            <td>Together</td>
            <td className="number">
              {(sizes.files - sum(left, 'files')).toLocaleString('en')}
            </td>
            <td className="number">{size(sizes.bytes - sum(left, 'bytes'))}</td>
          </tr>
        </tbody>
      </table>
      {sizes.unreadable > 0 && (
        <p className="bad">
          {count(sizes.unreadable, 'folder')} could not be opened, so the real size is larger.
        </p>
      )}
      <p className="muted">Before compression. New folders are included automatically.</p>
    </div>
  );
}

function sum(folders: Sizes['folders'], what: 'bytes' | 'files'): number {
  return folders.reduce((sum, folder) => sum + folder[what], 0);
}

/** Something to copy, such as a command. */
export function Code({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);
  const { error, run } = useAction();
  return (
    <div className="stack">
      <div className="row top">
        <code className="grow">{text}</code>
        <Button
          onClick={() =>
            run(async () => {
              await navigator.clipboard.writeText(text);
              setCopied(true);
            })
          }
        >
          {copied ? 'Copied' : 'Copy'}
        </Button>
      </div>
      <Problem text={error} />
    </div>
  );
}
