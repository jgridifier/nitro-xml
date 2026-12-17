// SPDX-License-Identifier: MIT
// Design > Variants > Colors and Fonts (#1429): PowerPoint's built-in colour and font schemes, for the menus and the
// Customize dialog. The engine holds the same list (nitro-xml-pptx edit/theme_variant.rs) and owns what is applied;
// this list only draws the menu: names, the swatch strip and the faces in the tooltip.

/** [name, dk2, lt2, accent1..accent6] as the swatch strip shows them (Text/Background Dark 2, Light 2, six accents). */
export const COLOR_SCHEMES = [
  ["Office", "0E2841", "E8E8E8", "156082", "E97132", "196B24", "0F9ED5", "A02B93", "4EA72E"],
  ["Office 2013 - 2022", "44546A", "E7E6E6", "4472C4", "ED7D31", "A5A5A5", "FFC000", "5B9BD5", "70AD47"],
  ["Office 2007 - 2010", "1F497D", "EEECE1", "4F81BD", "C0504D", "9BBB59", "8064A2", "4BACC6", "F79646"],
  ["Grayscale", "000000", "F8F8F8", "DDDDDD", "B2B2B2", "969696", "808080", "5F5F5F", "4D4D4D"],
  ["Blue Warm", "242852", "ACCBF9", "4A66AC", "629DD1", "297FD5", "7F8FA9", "5AA2AE", "9D90A0"],
  ["Blue", "17406D", "DBEFF9", "0F6FC6", "009DD9", "0BD0D9", "10CF9B", "7CCA62", "A5C249"],
  ["Blue II", "335B74", "DFE3E5", "1CADE4", "2683C6", "27CED7", "42BA97", "3E8853", "62A39F"],
  ["Blue Green", "373545", "CEDBE6", "3494BA", "58B6C0", "75BDA7", "7A8C8E", "84ACB6", "2683C6"],
  ["Green", "455F51", "E3DED1", "549E39", "8AB833", "C0CF3A", "029676", "4AB5C4", "0989B1"],
  ["Green Yellow", "455F51", "E3DED1", "99CB38", "63A537", "37A76F", "44C1A3", "4EB3CF", "51C3F9"],
  ["Yellow", "39302A", "E5DEDB", "FFCA08", "F8931D", "CE8D3E", "EC7016", "E64823", "9C6A6A"],
  ["Yellow Orange", "4E3B30", "FBEEC9", "F0A22E", "A5644E", "B58B80", "C3986D", "A19574", "C17529"],
  ["Orange", "637052", "CCDDEA", "E48312", "BD582C", "865640", "9B8357", "C2BC80", "94A088"],
  ["Orange Red", "696464", "E9E5DC", "D34817", "9B2D1F", "A28E6A", "956251", "918485", "855D5D"],
  ["Red Orange", "505046", "EEECE1", "E84C22", "FFBD47", "B64926", "FF8427", "CC9900", "B22600"],
  ["Red", "323232", "E5C243", "A5300F", "D55816", "E19825", "B19C7D", "7F5F52", "B27D49"],
  ["Red Violet", "454551", "D8D9DC", "E32D91", "C830CC", "4EA6DC", "4775E7", "8971E1", "D54773"],
  ["Violet", "373545", "DCD8DC", "AD84C6", "8784C7", "5D739A", "6997AF", "84ACB6", "6F8183"],
  ["Violet II", "632E62", "EAE5EB", "92278F", "9B57D3", "755DD9", "665EB8", "45A5ED", "5982DB"],
  ["Median", "775F55", "EBDDC3", "94B6D2", "DD8047", "A5AB81", "D8B25C", "7BA79D", "968C8C"],
  ["Paper", "444D26", "FEFAC9", "A5B592", "F3A447", "E7BC29", "D092A7", "9C85C0", "809EC2"],
  ["Marquee", "5E5E5E", "DDDDDD", "418AB3", "A6B727", "F69200", "838383", "FEC306", "DF5327"],
  ["Slipstream", "212745", "B4DCFA", "4E67C8", "5ECCF3", "A7EA52", "5DCEAF", "FF8021", "F14124"],
  ["Aspect", "323232", "E3DED1", "F07F09", "9F2936", "1B587C", "4E8542", "604878", "C19859"],
];

/** [name, Headings, Body]. */
export const FONT_SCHEMES = [
  ["Office", "Aptos Display", "Aptos"],
  ["Office 2013 - 2022", "Calibri Light", "Calibri"],
  ["Office 2007 - 2010", "Cambria", "Calibri"],
  ["Calibri", "Calibri", "Calibri"],
  ["Arial", "Arial", "Arial"],
  ["Corbel", "Corbel", "Corbel"],
  ["Candara", "Candara", "Candara"],
  ["Franklin Gothic", "Franklin Gothic Medium", "Franklin Gothic Book"],
  ["Century Gothic", "Century Gothic", "Century Gothic"],
  ["Tw Cen MT", "Tw Cen MT", "Tw Cen MT"],
  ["Cambria", "Cambria", "Cambria"],
  ["Garamond", "Garamond", "Garamond"],
  ["Georgia", "Georgia", "Georgia"],
  ["Gill Sans MT", "Gill Sans MT", "Gill Sans MT"],
  ["Trebuchet MS", "Trebuchet MS", "Trebuchet MS"],
  ["Verdana", "Verdana", "Verdana"],
  ["Times New Roman-Arial", "Times New Roman", "Arial"],
  ["Arial-Times New Roman", "Arial", "Times New Roman"],
];

/** The twelve slots the Customize Colors dialog edits, with PowerPoint's labels. */
export const COLOR_SLOTS = [
  ["dk1", "Text/Background - Dark 1"],
  ["lt1", "Text/Background - Light 1"],
  ["dk2", "Text/Background - Dark 2"],
  ["lt2", "Text/Background - Light 2"],
  ["accent1", "Accent 1"],
  ["accent2", "Accent 2"],
  ["accent3", "Accent 3"],
  ["accent4", "Accent 4"],
  ["accent5", "Accent 5"],
  ["accent6", "Accent 6"],
  ["hlink", "Hyperlink"],
  ["folHlink", "Followed Hyperlink"],
];
