# NotepadEX's terminal: marks each prompt, command and result (OSC 133) and
# says which folder the shell is in. zsh reads this as its .zshenv; the
# user's own files are read as ever, but not in Restricted Mode, where they
# are closed: zsh looks for them beside this one then.
if [[ -n "${NOTEPADEX_RESTRICTED-}" ]]; then
	unset NEX_ZDOTDIR
elif [[ -n "${NEX_ZDOTDIR+x}" ]]; then
	export ZDOTDIR="$NEX_ZDOTDIR"
	unset NEX_ZDOTDIR
else
	unset ZDOTDIR
fi
if [[ -z "${NOTEPADEX_RESTRICTED-}" && -r "${ZDOTDIR-$HOME}/.zshenv" ]]; then
	source "${ZDOTDIR-$HOME}/.zshenv"
fi

if [[ -o interactive && -z "${__nex_ran+x}" ]]; then
	typeset -g __nex_ran=0

	__nex_escape() {
		emulate -L zsh
		local s=${1//\\/\\\\}
		s=${s//$'\n'/\\x0a}
		s=${s//;/\\x3b}
		REPLY=${s//[[:cntrl:]]/}
	}

	__nex_precmd() {
		local st=$? REPLY
		# (macOS sets it for every zsh)
		[[ -n "${NOTEPADEX_RESTRICTED-}" ]] && unset HISTFILE
		if [[ $__nex_ran == 1 ]]; then
			printf '\e]133;D;%s\a' $st
		fi
		__nex_ran=0
		__nex_escape "$PWD"
		printf '\e]633;P;Cwd=%s\a' "$REPLY"
		# last, after a theme has set the prompt
		if [[ $precmd_functions[-1] != __nex_precmd ]]; then
			precmd_functions=(${precmd_functions:#__nex_precmd} __nex_precmd)
			__nex_first=1
		fi
		if [[ $PS1 != *'133;B'* ]]; then
			PS1=$'%{\e]133;A\a%}'$PS1$'%{\e]133;B\a%}'
		fi
	}

	__nex_preexec() {
		local REPLY
		__nex_escape "$1"
		printf '\e]633;E;%s\a\e]133;C\a' "$REPLY"
		__nex_ran=1
	}

	typeset -ga precmd_functions preexec_functions
	precmd_functions+=(__nex_precmd)
	preexec_functions+=(__nex_preexec)
fi
