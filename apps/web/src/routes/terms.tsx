import { createFileRoute } from "@tanstack/react-router";
import { Terms } from "../components/Terms";
import { PRODUCT_NAME, SITE_URL } from "../site";

/** anyba.se/terms, the terms of service URL given to Google Play and the App Store. */
export const Route = createFileRoute("/terms")({
  head: () => ({
    meta: [
      { title: `Terms of service — ${PRODUCT_NAME}` },
      { name: "description", content: `Terms of service for ${PRODUCT_NAME} and anyba.se.` },
      { property: "og:url", content: `${SITE_URL}/terms` },
    ],
  }),
  component: Terms,
});
