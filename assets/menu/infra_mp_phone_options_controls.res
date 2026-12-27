#base "bases/infra_phone.res"
#base "bases/infra_options_menu_controls_list.res"

"infra_mp_phone_options_controls.res"
{
	"options"
	{
		"ControlName"		"CINFRAOptionsMenu"
		"xpos"				"0"
		"ypos"				"64"
		"zpos"				"1"
		"wide"				"450"
		"tall"				"686"

		"shortlabels"		"1"

		"list"
		{
			"ControlName"		"CINFRAMenuItemList"
			"xpos"				"0"
			"ypos"				"0"
			"zpos"				"0"
			"wide"				"440" // 20 padding for scrollbar
			"tall"				"686"

			"button_bind_walkietalkie"
			{
				"ControlName"		"CINFRAOptionsMenuBind"
				"labelText"			"Equip Walkie-Talkie"
				"bind"				"walkietalkie"
				"listposition"		"19"
			}

			// The game's own list follows one place further down.
			"button_bind_11"
			{
				"listposition"		"20"
			}

			"button_bind_12"
			{
				"listposition"		"21"
			}

			"button_bind_13"
			{
				"listposition"		"22"
			}

			"button_bind_14"
			{
				"listposition"		"23"
			}

			"button_bind_15"
			{
				"listposition"		"24"
			}

			"button_bind_16"
			{
				"listposition"		"25"
			}

			"spacer_interaction"
			{
				"listposition"		"26"
			}

			"button_bind_17"
			{
				"listposition"		"27"
			}

			"button_bind_18"
			{
				"listposition"		"28"
			}

			"spacer_saveload"
			{
				"listposition"		"29"
			}

			"button_resetcontrolstodefaults"
			{
				"listposition"		"30"
			}

			"apply_button"
			{
				"ControlName"		"CINFRAOptionsMenuCycleableButton"
				"labelText"			"#GameUI_Apply"
				"command"			"apply"
				"listposition"		"100"
			}

			"back_button"
			{
				"ControlName"		"CINFRAOptionsMenuCycleableButton"
				"labelText"			"#GameUI_Back"
				"command"			"switchscreen scripts/screens/infra_phone_options.res"
				"listposition"		"101"
			}
		}
	}
}
