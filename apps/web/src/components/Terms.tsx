import type { ReactNode } from "react";
import { Link } from "@tanstack/react-router";
import { COMPANY_NAME, CONTACT_EMAIL, PRODUCT_NAME, REPO_URL } from "../site";

export const TERMS_UPDATED = "December 20, 2026";

/** Terms of service for the apps and anyba.se, linked from the app stores. */
export function Terms() {
  return (
    <main className="mx-auto w-full max-w-2xl px-6 py-16 sm:py-24">
      <Link
        to="/"
        className="inline-flex items-center gap-2.5 text-sm text-ink-muted no-underline transition-colors duration-150 ease-out hover:text-ink-strong"
      >
        <img src="/icon-192.png" alt="" width={24} height={24} className="h-6 w-6" />
        {PRODUCT_NAME}
      </Link>

      <h1 className="mt-10 text-2xl font-semibold tracking-tight text-ink-strong sm:text-3xl">Terms of service</h1>
      <p className="mt-3 text-xs text-ink-faint">Last updated {TERMS_UPDATED}</p>

      <p className="mt-8 text-[0.9375rem] leading-relaxed text-ink-secondary">
        These terms are between you and {COMPANY_NAME} and cover the official {PRODUCT_NAME} apps for macOS, Windows,
        Linux, Android, and iPhone, and this website. By downloading or using {PRODUCT_NAME}, you agree to these terms
        and our{" "}
        <Link to="/privacy" className="text-link">
          Privacy policy
        </Link>
        .
      </p>

      <Section title="Source code and official apps">
        <p>
          {PRODUCT_NAME}'s source code is published on{" "}
          <a href={REPO_URL} target="_blank" rel="noreferrer" className="text-link">
            GitHub
          </a>
          . These terms cover the official apps distributed by {COMPANY_NAME} and anyba.se; any copy you build from
          source is governed by the repository's license.
        </p>
      </Section>

      <Section title="Your databases and data">
        <p>
          {PRODUCT_NAME} connects directly from your device to the PostgreSQL, MySQL, and Redis servers you configure.
          You are responsible for having permission to access those servers, keeping backups of your data, and reviewing
          queries, edits, and deletes before running them.
        </p>
      </Section>

      <Section title="Acceptable use">
        <p>
          Use {PRODUCT_NAME} lawfully and only with databases, credentials, and networks you are authorized to access.
        </p>
      </Section>

      <Section title="Pricing">
        <p>
          {PRODUCT_NAME} is currently free. If {COMPANY_NAME} offers optional paid features in the future, clear pricing
          and terms will be shared before you pay anything.
        </p>
      </Section>

      <Section title="Disclaimers and liability">
        <p>
          {PRODUCT_NAME} is provided "as is" and "as available" without warranties of any kind. To the fullest extent
          permitted by law, {COMPANY_NAME} is not liable for data loss, unintended changes to your databases, or
          indirect, incidental, special, or consequential damages arising from your use of {PRODUCT_NAME}.
        </p>
      </Section>

      <Section title="Changes and contact">
        <p>
          Changes to these terms are posted on this page with a new date. Continued use of {PRODUCT_NAME} after changes
          take effect means you accept the updated terms. Questions: {COMPANY_NAME},{" "}
          <a href={`mailto:${CONTACT_EMAIL}`} className="text-link">
            {CONTACT_EMAIL}
          </a>
          .
        </p>
      </Section>
    </main>
  );
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="mt-10 border-t border-border pt-8">
      <h2 className="section-label">{title}</h2>
      <div className="mt-4 space-y-4 text-sm leading-relaxed text-ink-secondary">{children}</div>
    </section>
  );
}
