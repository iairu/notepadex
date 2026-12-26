# NotepadEX's terminal: marks each prompt, command and result (OSC 133) and
# says which folder the shell is in. bash reads this in place of ~/.bashrc,
# which it reads itself first. In Restricted Mode the user's own files are
# closed: they often hold keys.
if [ -n "${NOTEPADEX_RESTRICTED-}" ]; then
	unset NEX_SHELL_LOGIN
elif [ -n "${NEX_SHELL_LOGIN-}" ]; then
	unset NEX_SHELL_LOGIN
	[ -r /etc/profile ] && . /etc/profile
	if [ -r ~/.bash_profile ]; then
		. ~/.bash_profile
	elif [ -r ~/.bash_login ]; then
		. ~/.bash_login
	elif [ -r ~/.profile ]; then
		. ~/.profile
	fi
elif [ -r ~/.bashrc ]; then
	. ~/.bashrc
fi

if [[ $- == *i* && -z "${__nex_ran+x}" ]]; then
	__nex_ran=0
	__nex_none=

	__nex_before() {
		local status=$?
		if [[ $__nex_ran == 1 ]]; then
			printf '\e]133;D;%s\a' "$status"
		elif ((BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] < 404)); then
			# no PS0: the terminal sees whether a command was typed
			printf '\e]133;D;%s\a' "$status"
		fi
		__nex_ran=0
		return "$status"
	}

	__nex_after() {
		local status=$? dir=$PWD
		case ${OSTYPE-} in
		msys* | cygwin*) dir=$(cygpath -w "$PWD" 2>/dev/null) || dir=$PWD ;;
		esac
		dir=${dir//[[:cntrl:]]/}
		printf '\e]633;P;Cwd=%s\a' "${dir//\\/\\\\}"
		# a prompt that sets PS1 anew each time gets its marks anew
		if [[ $PS1 != *'133;B'* ]]; then
			PS1='\[\e]133;A\a\]'$PS1'\[\e]133;B\a\]'
		fi
		return "$status"
	}

	# shown once a command is read; the arithmetic notes that one ran
	PS0=${PS0-}'\e]133;C\a${__nex_none:$((__nex_ran = 1, 0)):0}'

	if [[ "$(declare -p PROMPT_COMMAND 2>/dev/null)" == 'declare -a'* ]]; then
		PROMPT_COMMAND=(__nex_before "${PROMPT_COMMAND[@]}" __nex_after)
	else
		PROMPT_COMMAND="__nex_before
${PROMPT_COMMAND-}
__nex_after"
	fi
fi
