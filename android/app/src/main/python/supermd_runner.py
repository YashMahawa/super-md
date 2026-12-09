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
    if site not in sys.path:
        sys.path.insert(0, site)
    # Chaquopy's native libraries (OpenBLAS, libc++, FreeType…) sit in chaquopy/lib;
    # load them first so extension modules that need them find them by name.
    folder = os.path.join(site, "chaquopy", "lib")
    pending = sorted(name for name in os.listdir(folder) if name.endswith(".so")) if os.path.isdir(folder) else []
    while pending:
        failed = []
        for name in pending:
            try:
                ctypes.CDLL(os.path.join(folder, name), mode=ctypes.RTLD_GLOBAL)
            except Exception:  # Chaquopy's loader raises its own errors too
                failed.append(name)
        if len(failed) == len(pending):
            break
        pending = failed


def run(code, cache, site):
    _use_packages(site)
    os.environ["MPLCONFIGDIR"] = cache
    os.environ["MPLBACKEND"] = "Agg"
    stdout, stderr = io.StringIO(), io.StringIO()
    images, ok, missing = [], True, None
    namespace = {"__name__": "__reze__"}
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
