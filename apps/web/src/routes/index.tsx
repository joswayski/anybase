import { createFileRoute } from "@tanstack/react-router";
import { Home } from "../components/Home";
import { SCREENSHOTS } from "../site";

export const Route = createFileRoute("/")({
  head: () => ({
    links: [{ rel: "preload", href: SCREENSHOTS[0].src, as: "image", type: "image/webp" }],
  }),
  component: HomeRoute,
});

function HomeRoute() {
  return <Home latestChanges={__LATEST_CHANGES__} downloadSizes={__DOWNLOAD_SIZES__} builtAt={__BUILT_AT__} />;
}
