# Looks at a folder when the shell gets there, before the prompt does. See projects.nix.
__doma_entered() {
  # The prompt may show how the last command ended.
  local status=$? each rest=()
  # ~/.bashrc has put its own things in front meanwhile, and those may ask Git something.
  if [[ ${PROMPT_COMMAND[0]-} != __doma_entered ]]; then
    for each in "${PROMPT_COMMAND[@]}"; do
      [[ $each == __doma_entered ]] || rest+=("$each")
    done
    PROMPT_COMMAND=(__doma_entered "${rest[@]}")
  fi
  if [[ $PWD != "${__doma_at-}" ]]; then
    __doma_at=$PWD
    [[ ! -x @program@ ]] || @program@ entered "$PWD"
  fi
  return "$status"
}
# Not in the first place, which a line such as PROMPT_COMMAND=... in ~/.bashrc overwrites.
PROMPT_COMMAND=("${PROMPT_COMMAND[@]-}" __doma_entered)
# The first folder. Ctrl+C ends only the waiting and not the rest of the start.
__doma_at=$PWD
if [[ -x @program@ ]]; then
  trap : INT
  @program@ entered "$PWD"
  trap - INT
fi
