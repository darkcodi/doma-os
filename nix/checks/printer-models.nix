# Every file that `crates/printing/data/models.tsv` names is really in the package of its driver, as `flake.lock` has it. If not,
# the list has to be made again: docs/DEVELOPMENT.md, "The list of printers".
{ pkgs }:
pkgs.runCommand "doma-printer-models" { } ''
  list=${../../crates/printing/data/models.tsv}
  # The names are those of `Driver::around` in `crates/printing/src/drivers.rs`.
  while IFS=$'\t' read -r driver name file _; do
    case $driver in
      brlaser) grep -qF "PCFileName \"$file.ppd\"" ${pkgs.brlaser}/share/cups/drv/brlaser.drv ;;
      splix) [ -e "${pkgs.splix}/share/cups/model/$file.ppd" ] ;;
      epson-escpr) [ -e "${pkgs.epson-escpr}/share/cups/model/epson-inkjet-printer-escpr/Epson-$file-epson-escpr-en.ppd" ] ;;
      epson-escpr2) [ -e "${pkgs.epson-escpr2}/share/cups/model/epson-inkjet-printer-escpr2/Epson-$file-epson-escpr2-en.ppd" ] ;;
    esac || echo "$driver has no $file, for $name"
  done < <(grep -E '^(brlaser|splix|epson-escpr2?)'$'\t' $list) > gone
  cat gone
  [ ! -s gone ]
  touch $out
''
