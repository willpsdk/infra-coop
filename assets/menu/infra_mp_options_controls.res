#base "bases/infra_options_menu_controls_list.res"

"infra_mp_options_controls.res"
{
	"background"
	{
		"ControlName"		"Panel"
		"xpos"				"0"
		"ypos"				"0"
		"zpos"				"-1"
		"wide"				"540"
		"tall"				"800"
		"paintBackground"	"1"
		"bgColor_override"	"70 70 70 1"
	}

	"options"
	{
		"ControlName"		"CINFRAOptionsMenu"
		"xpos"				"0"
		"ypos"				"0"
		"zpos"				"0"
		"wide"				"540"
		"tall"				"800"

		"list"
		{
			"ControlName"		"CINFRAMenuItemList"
			"xpos"				"50"
			"ypos"				"40"
			"zpos"				"0"
			"wide"				"460" // 440 but we need 20 more for the scrollbar padding
			"tall"				"640"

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
				"command"			"engine ent_fire menu_main_relay trigger"
				"listposition"		"101"
			}
		}
	}
}
