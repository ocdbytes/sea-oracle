"""Run the venv's pip resolver, without preparing source or off-index links."""

import re
import sys
from urllib.parse import urlsplit

from pip._internal.cli.main import main
from pip._internal.exceptions import InstallationError
from pip._internal.network.session import PipSession
from pip._internal.operations.prepare import RequirementPreparer


send = PipSession.send
prepare = RequirementPreparer.prepare_linked_requirement


def send_pypi(self, request, **kwargs):
    url = urlsplit(request.url)
    if url.scheme != "https" or url.netloc not in ("pypi.org", "files.pythonhosted.org"):
        raise InstallationError("The MLX-LM resolver only contacts PyPI over HTTPS")
    return send(self, request, **kwargs)


def prepare_wheel(self, req, *args, **kwargs):
    # --only-binary filters the index, but does not reject direct source
    # references in package metadata before pip tries to prepare them.
    link = req.link
    if link is None or not link.is_wheel or not re.fullmatch(
        r"https://files\.pythonhosted\.org/packages/(?:[a-zA-Z0-9]+/)+[a-zA-Z0-9][a-zA-Z0-9_.+-]*\.whl",
        link.url_without_fragment,
    ):
        raise InstallationError("The MLX-LM resolver only prepares official PyPI wheels")
    return prepare(self, req, *args, **kwargs)


def forbid_build_subprocess(event, _args):
    if event in ("subprocess.Popen", "os.exec", "os.fork", "os.posix_spawn", "os.system"):
        raise InstallationError("The MLX-LM resolver does not run build subprocesses")


PipSession.send = send_pypi
RequirementPreparer.prepare_linked_requirement = prepare_wheel
sys.addaudithook(forbid_build_subprocess)
sys.exit(main(sys.argv[1:]))
