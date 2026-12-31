import '../../css/home.css';
import { Head, Link, usePage } from '@inertiajs/react';
import { Moon, Sun } from 'lucide-react';
import bankMatchDark from '../../images/home/bank-match-dark.webp';
import bankMatchLight from '../../images/home/bank-match-light.webp';
import draftDark from '../../images/home/draft-dark.webp';
import draftLight from '../../images/home/draft-light.webp';
import overviewDark from '../../images/home/overview-dark.webp';
import overviewLight from '../../images/home/overview-light.webp';
import phoneDark from '../../images/home/phone-dark.webp';
import phoneLight from '../../images/home/phone-light.webp';
import reportDark from '../../images/home/report-dark.webp';
import reportLight from '../../images/home/report-light.webp';
import { AskDemo } from '@/components/home/AskDemo';
import { BotDemo } from '@/components/home/BotDemo';
import { BuwizLogo } from '@/components/home/BuwizLogo';
import { LinkPreview } from '@/components/home/LinkPreview';
import { useTheme } from '@/components/ThemeContext';
import type { SharedProps } from '@/types/books';

const BUWIZ_FORMS = 'https://forms.buwiz.com';

const FEATURES = [
    {
        title: 'Match your bank',
        text: 'Bring in a statement. See which lines have no entry yet.',
        light: bankMatchLight,
        dark: bankMatchDark,
        size: { width: 592, height: 640 },
        alt: 'A bank line that has no entry yet, with a button to create one',
    },
    {
        title: 'Read your reports',
        text: 'Open profit and loss, balance sheet or cash flow any day.',
        light: reportLight,
        dark: reportDark,
        size: { width: 732, height: 968 },
        alt: 'The profit and loss report for December',
    },
    {
        title: 'Approve every entry',
        text: 'Drafts wait for a person. Nothing posts until you say so.',
        light: draftLight,
        dark: draftDark,
        size: { width: 772, height: 434 },
        alt: 'A balanced draft entry, with buttons to save it or post it',
    },
];

const WAYS_TO_FILE = [
    {
        name: 'Hand it to Buwiz Bot',
        text: 'Give it your spreadsheet. It does the work and stops to ask you.',
        link: { href: '#bot', label: 'Watch it work' },
        fills: 'Buwiz Bot',
        files: 'Buwiz Bot, after your OK',
        pays: 'Buwiz Bot, on your bank’s page',
    },
    {
        name: 'Export it yourself',
        text: 'Download your BIR totals from Buwiz Books and open them in Buwiz Forms.',
        link: { href: BUWIZ_FORMS, label: 'Open Buwiz Forms' },
        fills: 'Buwiz Forms',
        files: 'You, in Buwiz Forms',
        pays: 'You, at your bank',
    },
    {
        name: 'Link Buwiz Books in Buwiz Forms',
        soon: true,
        text: 'Connect once. Buwiz Forms reads your BIR totals from your books, no files to move.',
        link: { href: '#link', label: 'See how it will work' },
        fills: 'Buwiz Forms',
        files: 'You, in Buwiz Forms',
        pays: 'You, at your bank',
    },
];

export default function Welcome() {
    const { auth, sign_up_open: signUpOpen } = usePage<SharedProps>().props;
    const { resolved, setMode } = useTheme();
    const dark = resolved === 'dark';
    const signIn = auth.user ? 'Open Buwiz Books' : 'Sign in';
    const start =
        signUpOpen && !auth.user
            ? { href: '/register', label: 'Create an account' }
            : { href: '/login', label: signIn };

    return (
        <div className="home-page">
            <Head title="Buwiz Books: know your numbers">
                <meta
                    name="description"
                    content="Bookkeeping for businesses in the Philippines. Keep every peso in order, then file your taxes with Buwiz Forms."
                />
                <link
                    rel="stylesheet"
                    href="https://fonts.bunny.net/css?family=host-grotesk:300,400,500,600,700,800&display=swap"
                />
            </Head>

            <header className="home-nav">
                <div>
                    <a href="#top" aria-label="Buwiz Books">
                        <BuwizLogo product="Books" />
                    </a>
                    <nav aria-label="Sections">
                        <a href="#ask">Ask Buwiz</a>
                        <a href="#tax">File taxes</a>
                        <a href="#link">Link your books</a>
                    </nav>
                    <div className="home-nav-actions">
                        <button
                            type="button"
                            className="theme-switch"
                            aria-label={dark ? 'Use light mode' : 'Use dark mode'}
                            onClick={() => setMode(dark ? 'light' : 'dark')}
                        >
                            {dark ? <Sun size={18} aria-hidden /> : <Moon size={18} aria-hidden />}
                            <span>{dark ? 'Light' : 'Dark'}</span>
                        </button>
                        <Link href="/login" className="home-button strong">
                            {auth.user ? 'My books' : signIn}
                        </Link>
                    </div>
                </div>
            </header>

            <main id="top">
                <div className="home-width home-hero">
                    <h1>
                        Know <b>your numbers.</b>
                    </h1>
                    <p className="lead">
                        Buwiz Books keeps every peso in order. When taxes are due, Buwiz Forms takes it from there.
                    </p>
                    <div className="home-hero-actions">
                        <Link href={start.href} className="home-button">
                            {start.label}
                        </Link>
                        <a href="#ask" className="home-button strong">
                            Ask Buwiz
                        </a>
                    </div>
                </div>
                <div className="home-width">
                    <div className="home-stage">
                        <picture>
                            <source
                                media="(max-width: 700px)"
                                srcSet={dark ? phoneDark : phoneLight}
                                width={640}
                                height={1280}
                            />
                            <img
                                src={dark ? overviewDark : overviewLight}
                                width={2000}
                                height={1250}
                                alt="The Buwiz Books overview page: cash on hand, net income, drafts and recent transactions"
                            />
                        </picture>
                    </div>
                </div>

                <section className="home-width home-section" id="ask">
                    <div className="home-panel cool centered">
                        <div className="home-heading">
                            <h2>
                                Want an answer?
                                <b>Ask Buwiz.</b>
                            </h2>
                            <p className="lead">
                                Ask about your money in plain words. Tell it to add what’s missing. It drafts, you
                                approve.
                            </p>
                        </div>
                        <AskDemo dark={dark} />
                    </div>
                </section>

                <section className="home-width home-section" id="see">
                    <div className="home-heading centered">
                        <h2>
                            Still guessing
                            <b>where the money went?</b>
                        </h2>
                    </div>
                    <div className="home-features">
                        {FEATURES.map((feature) => (
                            <div key={feature.title}>
                                <h3>{feature.title}</h3>
                                <p>{feature.text}</p>
                                <div className="home-feature-picture">
                                    <img
                                        src={dark ? feature.dark : feature.light}
                                        {...feature.size}
                                        alt={feature.alt}
                                        loading="lazy"
                                    />
                                </div>
                            </div>
                        ))}
                    </div>
                </section>

                <section className="home-width home-section" id="tax">
                    <div className="home-heading">
                        <h2>
                            Ready to file?
                            <b>Pick your way.</b>
                        </h2>
                        <p className="lead">
                            Buwiz Books gets your tax numbers ready. Filing happens in Buwiz Forms. Choose how they get
                            there.
                        </p>
                    </div>
                    <table className="ways-to-file">
                        <thead>
                            <tr>
                                <th scope="col">Way</th>
                                <th scope="col">Fills the form</th>
                                <th scope="col">Files with the BIR</th>
                                <th scope="col">Pays the tax</th>
                            </tr>
                        </thead>
                        <tbody>
                            {WAYS_TO_FILE.map((way) => (
                                <tr key={way.name}>
                                    <th scope="row">
                                        <b>
                                            {way.name} {way.soon && <span className="coming-soon">Coming soon</span>}
                                        </b>
                                        <p>{way.text}</p>
                                        <a href={way.link.href}>{way.link.label}</a>
                                    </th>
                                    <td data-label="Fills the form">{way.fills}</td>
                                    <td data-label="Files with the BIR">{way.files}</td>
                                    <td data-label="Pays the tax">{way.pays}</td>
                                </tr>
                            ))}
                        </tbody>
                    </table>
                </section>

                <section className="home-width home-section" id="link">
                    <div className="home-panel warm home-link">
                        <div className="home-heading">
                            <span className="coming-soon">Coming soon</span>
                            <h2>
                                Filing in Buwiz Forms?
                                <b>Link your books.</b>
                            </h2>
                            <p className="lead">
                                Open Buwiz Forms with your Buwiz account. It loads every tax profile you own, and the
                                ones clients shared with you or your firm. Pick one and link its Buwiz Books. Forms
                                fills in the numbers, and you file.
                            </p>
                        </div>
                        <LinkPreview />
                    </div>
                </section>

                <section className="home-width home-section" id="bot">
                    <div className="home-heading centered">
                        <h2>
                            Too busy to file?
                            <b>Let Buwiz Bot do it.</b>
                        </h2>
                        <p className="lead">
                            It fills the form, checks it, files it from the Buwiz app and pays on your bank’s own page.
                            It asks for your OK before it files or pays.
                        </p>
                    </div>
                    <BotDemo dark={dark} />
                </section>

                <section className="home-phone">
                    <div className="home-width">
                        <div className="home-heading">
                            <h2>
                                Take your books
                                <b>anywhere.</b>
                            </h2>
                            <p className="lead">Open Buwiz Books in your phone’s browser. Nothing to install.</p>
                        </div>
                        <div className="home-phone-frame">
                            <img
                                src={dark ? phoneDark : phoneLight}
                                width={640}
                                height={1280}
                                alt="Buwiz Books open on a phone"
                                loading="lazy"
                            />
                        </div>
                    </div>
                </section>

                <section className="home-close">
                    <h2>
                        Ready to <b>know your numbers?</b>
                    </h2>
                    <Link href={start.href} className="home-button">
                        {start.label}
                    </Link>
                </section>
            </main>

            <footer className="home-width home-footer">
                <BuwizLogo product="Books" />
                <p>Bookkeeping for businesses in the Philippines. Sample figures shown.</p>
                <a href={BUWIZ_FORMS}>Buwiz Forms</a>
                <Link href="/login">{signIn}</Link>
            </footer>
        </div>
    );
}
