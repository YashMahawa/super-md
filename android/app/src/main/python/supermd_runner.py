"""Runs one note cell. Packages come from the private folder Settings › Python fills."""
import base64
import contextlib
import ctypes
import io
import json
import os
import sys
import traceback


def _use_packages(site):
    """Put the packages on the path and load Chaquopy's native libraries
    (OpenBLAS, libc++, FreeType…) from chaquopy/lib by path, so extension
    modules that need them by name find them already loaded."""
    if site not in sys.path:
        sys.path.insert(0, site)
    import _ctypes
    folder = os.path.join(site, "chaquopy", "lib")
    pending = []
    if os.path.isdir(folder):
        for name in sorted(os.listdir(folder)):
            path = os.path.join(folder, name)
            try:
                with open(path, "rb") as file:
                    if file.read(4) == b"\x7fELF":
                        pending.append(path)
            except OSError:
                pass
    errors = {}
    while pending:
        failed = []
        for path in pending:
            try:
                _ctypes.dlopen(path, os.RTLD_NOW | os.RTLD_GLOBAL)
            except OSError as error:
                errors[path] = str(error)
                failed.append(path)
        if len(failed) == len(pending):
            for path in failed:
                print("Couldn't load {}: {}".format(os.path.basename(path), errors[path]), file=sys.stderr)
            break
        pending = failed


def run(code, cache, site):
    _use_packages(site)
    os.environ["MPLCONFIGDIR"] = cache
    os.environ["MPLBACKEND"] = "Agg"
    stdout, stderr = io.StringIO(), io.StringIO()
    images, ok, missing = [], True, None
    namespace = {"__name__": "__reze__"}
    # Installed libraries warn about each other's deprecations; only the
    # cell's own warnings are worth showing.
    import warnings
    warnings.filterwarnings("ignore", category=DeprecationWarning)
    warnings.filterwarnings("ignore", category=PendingDeprecationWarning)
    try:
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            exec(compile(code, "<reze-cell>", "exec"), namespace, namespace)
            plt = sys.modules.get("matplotlib.pyplot")
            if plt is not None:
                for number in plt.get_fignums():
                    output = io.BytesIO()
                    plt.figure(number).savefig(output, format="svg", bbox_inches="tight")
                    images.append("data:image/svg+xml;base64," + base64.b64encode(output.getvalue()).decode("ascii"))
    except ModuleNotFoundError as error:
        ok = False
        missing = (error.name or "").split(".")[0] or None
        traceback.print_exc(file=stderr)
    except Exception:
        ok = False
        traceback.print_exc(file=stderr)
    finally:
        plt = sys.modules.get("matplotlib.pyplot")
        if plt is not None:
            plt.close("all")
    if missing:
        import reze_packages
        missing = reze_packages.provider(missing)
    return json.dumps(dict(stdout=stdout.getvalue(), stderr=stderr.getvalue(), images=images, ok=ok, missing=missing))
