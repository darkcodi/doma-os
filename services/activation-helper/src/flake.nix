# Written by Doma, and the same for every profile. Nothing a profile says is code: the folder this file is in
# holds it as JSON and plain files, and the Doma build reads them. Which build that is, is only in flake.lock.
{
  description = "A computer with Doma OS";

  inputs.doma.url = "flake:doma";

  outputs = { doma, ... }: doma.lib.fromFolder ./.;
}
