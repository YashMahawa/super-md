"""Run after any change to the site: python3 website/version-assets.py
Stamp /assets/..., /app.js and /styles.css URLs in the website HTML with ?v=<content hash> so browsers
never keep a stale capture under an unchanged filename (assets are cached 7 days)."""
import hashlib, pathlib, re

site = pathlib.Path(__file__).resolve().parent
# styles.css first: its font URLs must carry the same ?v as index.html's
# preload (else the browser fetches the font twice and warns), and its own
# hash must include them.
for page in ['styles.css', 'index.html']:
    p = site / page
    s = p.read_text()

    def stamp(m):
        url = m.group(1)
        f = site / url.lstrip('/')
        if not f.is_file():
            return m.group(0)
        h = hashlib.sha1(f.read_bytes()).hexdigest()[:8]
        return f'{url}?v={h}'

    s2 = re.sub(r'(/assets/[A-Za-z0-9_./-]+\.(?:webp|png|svg|jpg|mp4|mp3|css|woff2|ogg)|/app\.js|/styles\.css)(?:\?v=[0-9a-f]+)?', stamp, s)
    p.write_text(s2)
    print(page, len(re.findall(r'\?v=', s2)), 'stamped')
