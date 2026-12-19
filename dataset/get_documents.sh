#!/usr/bin/env bash
# The repository carries the dataset's gold data, cases, index, generator and
# scorers, but not the 1,234 rendered documents (about 250 MB). This script
# regenerates them with the generator's fixed seed.
#
#   bash dataset/get_documents.sh            # needs: pip install -r dataset/requirements.txt, poppler-utils
#
# Regenerated documents carry the same text, layout and degradations, and the
# gold files come out identical, but PDF bytes differ (creation timestamps),
# so eval/verify_manifest.py reports them as changed; that is expected.
# If you have the original folder, copy its data/documents, data/bundles and
# data/image_variants.tar here instead.
set -euo pipefail
cd "$(dirname "$0")"
python3 generator/build.py --out . --cases-per-workflow 26 --unknown-docs 40 --bundles-per-workflow 6 --seed 20261219
git diff --quiet -- data/gold data/cases data/index 2>/dev/null && echo "gold, cases and index unchanged: documents regenerated" \
  || echo "WARNING: gold data changed while regenerating; compare with git diff before scoring"
