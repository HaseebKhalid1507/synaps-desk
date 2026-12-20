The licence texts `scripts/pdf-packaging.py` checks the release package's
licence files against: what makes a file the whole of a licence.

- `<id>.template.txt`: the SPDX License List's matching template for each
  licence the check knows, from spdx/license-list-data tag v3.29.0 (commit
  31ba1a50e5397e00a304dbadc76531740e89ee48), `template/`, unchanged. Each
  is the licence's whole text, with `<<var;...;match="...">>` where a text
  may say its own thing (a copyright line, a holder's name, numbering) and
  `<<beginOptional>>...<<endOptional>>` around what it may leave out (a
  title, Apache's appendix).
- `equivalentwords.txt`: the SPDX matching guidelines' equivalent words
  (licence and license, and so on), from spdx/license-list-XML tag v3.29.0
  (commit b1dbeb5c8bca21af860a90e187f71d60b84a7a40), unchanged.

The check reads them as the SPDX matching guidelines do, in part: case,
white space, quote and dash forms, `©` for `(c)`, `https` for `http`,
the equivalent words, and decoration (comment and quote leaders at line
starts, Markdown emphasis, rules and box borders) aside. Every other word
and mark of the licence must be there, in order. Used by the check only;
nothing here goes into a package.
