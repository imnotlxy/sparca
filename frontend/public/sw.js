self.addEventListener("fetch", (event) => {
  const { request } = event;
  if (request.mode !== "navigate" || new URL(request.url).pathname !== "/")
    return;

  event.respondWith(
    fetch(request).catch(
      () =>
        new Response(
          `<!doctype html>
          <html lang="en">
            <meta charset="utf-8">
            <meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
            <meta name="color-scheme" content="light dark">
            <title>Sparca</title>
            <style>
              body { margin: 0; display: grid; place-content: center; min-height: 100dvh; text-align: center; font: 1rem system-ui; }
              a { color: inherit; padding: 1rem; }
            </style>
            <h1>Sparca</h1>
            <p>Cannot connect to the workspace.</p>
            <a href="/">Retry</a>
          </html>`,
          { headers: { "Content-Type": "text/html; charset=utf-8" } },
        ),
    ),
  );
});
