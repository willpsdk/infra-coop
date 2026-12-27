"infra_mp_outfit.res"
{
	"background"
	{
		"ControlName"			"Panel"
		"xpos"					"0"
		"ypos"					"0"
		"zpos"					"-3"
		"wide"					"890"
		"tall"					"490"
		"paintBackground"		"1"
		"bgColor_override"		"70 70 70 1"
	}

	"title"
	{
		"ControlName"			"Label"
		"xpos"					"50"
		"ypos"					"30"
		"zpos"					"-1"
		"wide"					"400"
		"tall"					"44"
		"textAlignment"			"west"
		"font"					"MenuLargeLight"
		"labelText"				"OUTFIT"
		"noshortcutsyntax"		"1"
	}

	"title_line"
	{
		"ControlName"			"Panel"
		"xpos"					"50"
		"ypos"					"82"
		"zpos"					"-2"
		"wide"					"790"
		"tall"					"1"
		"paintBackground"		"1"
		"bgColor_override"		"150 150 150 255"
	}

	"picture_background"
	{
		"ControlName"			"Panel"
		"xpos"					"50"
		"ypos"					"100"
		"zpos"					"-2"
		"wide"					"180"
		"tall"					"360"
		"paintBackground"		"1"
		"bgColor_override"		"25 25 25 255"
	}

	"picture"
	{
		"ControlName"			"MaterialImage"
		"xpos"					"50"
		"ypos"					"100"
		"zpos"					"-1"
		"wide"					"180"
		"tall"					"360"
		"material"				"vgui/infra_mp/outfit_0_0"
	}

	"options"
	{
		"ControlName"		"CINFRAOptionsMenu"
		"xpos"				"270"
		"ypos"				"100"
		"zpos"				"0"
		"wide"				"570"
		"tall"				"220"

		"list"
		{
			"ControlName"		"CINFRAMenuItemList"
			"xpos"				"0"
			"ypos"				"0"
			"zpos"				"0"
			"wide"				"570"
			"tall"				"220"

			"button_character"
			{
				"ControlName"		"CINFRAOptionsMenuCycleableButton"
				"labelText"			"Character"
				"command"			"cycle character"
				"listposition"		"0"
			}

			"button_hat"
			{
				"ControlName"		"CINFRAOptionsMenuCycleableButton"
				"labelText"			"Headwear"
				"command"			"cycle hat"
				"listposition"		"1"
			}

			"spacer_back"
			{
				"ControlName"		"CINFRAMenuItemSpacer"
				"listposition"		"2"
			}

			"back_button"
			{
				"ControlName"		"CINFRAOptionsMenuCycleableButton"
				"labelText"			"#GameUI_Back"
				"command"			"coop"
				"listposition"		"3"
			}
		}
	}

	"status"
	{
		"ControlName"			"Label"
		"xpos"					"270"
		"ypos"					"356"
		"zpos"					"-1"
		"wide"					"570"
		"tall"					"104"
		"textAlignment"			"north-west"
		"font"					"MenuLarge"
		"labelText"				"Other players will see you like this, changes are saved automatically"
		"noshortcutsyntax"		"1"
		"wrap"					"1"
	}
}
