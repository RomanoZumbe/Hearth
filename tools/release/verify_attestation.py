"""Verify GitHub build provenance attestations without the gh CLI (tools/check_release.sh).

    python3 verify_attestation.py OWNER/REPO TAG FILE...        release assets
    python3 verify_attestation.py OWNER/REPO TAG --digest NAME sha256:HEX   an image

For each subject: its attestations come from GitHub's public API
(/repos/OWNER/REPO/attestations/sha256:DIGEST), each Sigstore bundle is verified with
sigstore-python against the public-good Sigstore instance, and the policy requires a
certificate issued to GitHub Actions for a workflow of OWNER/REPO run for TAG. The signed
in-toto statement must name the subject's digest. Prints PASS/FAIL lines; exit status 1 on a
failure. Needs: sigstore (`uv run --with sigstore python -I verify_attestation.py …`).
"""
import hashlib
import json
import sys
import urllib.request

from sigstore.models import Bundle
from sigstore.verify import Verifier, policy

API = "https://api.github.com"


def get(url):
    req = urllib.request.Request(url, headers={"accept": "application/vnd.github+json", "user-agent": "hearth-check-release"})
    with urllib.request.urlopen(req, timeout=60) as r:
        return json.load(r)


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def main():
    repo, tag, rest = sys.argv[1], sys.argv[2], sys.argv[3:]
    full = get(f"{API}/repos/{repo}")["full_name"]  # the exact case the certificates carry
    subjects = []
    if rest[:1] == ["--digest"]:
        subjects.append((rest[1], rest[2].split(":", 1)[1]))
    else:
        subjects = [(p, sha256(p)) for p in rest]
    want = policy.AllOf([
        policy.OIDCIssuer("https://token.actions.githubusercontent.com"),
        policy.GitHubWorkflowRepository(full),
        policy.GitHubWorkflowRef(f"refs/tags/{tag}"),
    ])
    verifier = Verifier.production()
    failures = 0
    for name, digest in subjects:
        try:
            atts = get(f"{API}/repos/{full}/attestations/sha256:{digest}").get("attestations", [])
        except Exception as e:
            atts, err = [], e
        if not atts:
            print(f"FAIL {name}: no attestation found on GitHub")
            failures += 1
            continue
        ok = False
        why = ""
        for a in atts:
            try:
                bundle = Bundle.from_json(json.dumps(a["bundle"]))
                ptype, payload = verifier.verify_dsse(bundle, want)
                st = json.loads(payload)
                if ptype != "application/vnd.in-toto+json" or not any(s.get("digest", {}).get("sha256") == digest for s in st.get("subject", [])):
                    why = "the statement doesn't name this file"
                    continue
                ok = True
                builder = st.get("predicate", {}).get("runDetails", {}).get("builder", {}).get("id", "")
                print(f"PASS {name}: provenance signed by GitHub Actions for {full}@{tag} ({builder.split('/')[-1] or st.get('predicateType')})")
                break
            except Exception as e:
                why = f"{type(e).__name__}: {e}"
        if not ok:
            print(f"FAIL {name}: {why}")
            failures += 1
    sys.exit(1 if failures else 0)


main()
