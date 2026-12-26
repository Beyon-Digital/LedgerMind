import type { APIRoute, GetStaticPaths } from "astro";
import { pageList } from "../../data/pages";
import { renderOgImage } from "../../lib/og";

export const getStaticPaths: GetStaticPaths = () =>
  pageList.map((page) => ({ params: { slug: page.slug }, props: { line: page.ogLine } }));

export const GET: APIRoute = async ({ props }) => {
  const image = await renderOgImage(String(props.line));
  return new Response(new Uint8Array(image), { headers: { "Content-Type": "image/png" } });
};
