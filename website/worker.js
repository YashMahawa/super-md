// Serves the site on reze.vexlor.dev and sends the old address there for good.
export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (url.hostname === "reze.agichaos.dev") {
      url.hostname = "reze.vexlor.dev";
      return Response.redirect(url.toString(), 301);
    }
    return env.ASSETS.fetch(request);
  },
};
